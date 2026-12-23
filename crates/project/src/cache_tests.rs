//! 옛 배치 변환·작업 트리 이동 시험 (ADR-0131).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use stellar_core_types::ids::StableId;
use stellar_document::component::definition::ComponentLibrary;
use stellar_document::context::fixtures::SceneBuilder;
use stellar_document::model::DocumentModel;
use stellar_git_porcelain::runner::argv;
use stellar_git_porcelain::trust::{GatedGitRunner, GitTrust};
use stellar_storage::chunk::id::ChunkId;
use stellar_storage::chunk::kinds::KIND_COMPONENT_LIBRARY;
use stellar_storage::chunk::planner::LogicalChunkState;
use stellar_storage::save::cancel::{run_save, CancelToken};
use stellar_storage::save::commit::SavedGenerationState;
use stellar_storage::save::plan::build_save_plan;

use crate::cache::{
    converted_marker, project_id, rebuild_from_text, verify_current_cache, Rebuild,
};
use crate::document_io::serialize::serialize_document;
use crate::document_io::session::{decode_extra_documents, decode_source, observe, OpenPlan};
use crate::document_io::source_v4::documents;
use crate::manifest::CURRENT_SCHEMA_VERSION;
use crate::test_git;

const PROJECT: &str = "0195c530-3acd-7bc1-8414-c213f61cb969";

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Temp {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("stellar-legacy-{name}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(
            path.join("stellar.yaml"),
            format!(
                "schema_version: {CURRENT_SCHEMA_VERSION}\nproject:\n  id: \"{PROJECT}\"\n  name: \"Legacy\"\ntarget_profiles: []\ndependencies: {{}}\n"
            ),
        )
        .unwrap();
        Temp(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sid(n: u64) -> StableId {
    StableId::new_v7(n, 0x0abc, 0x0123_4567_89ab)
}

fn document(base: u64) -> DocumentModel {
    SceneBuilder::new(sid(base + 1), sid(base + 2), sid(base + 3), sid(base + 10))
        .frame(sid(base + 11), sid(base + 10))
        .build()
}

fn library() -> ComponentLibrary {
    crate::document_io::source_v4::freeze_tests::interface_library(sid)
}

/// 옛 배치 프로젝트: 문서들과(있으면) component library chunk를 저장한 generation을 `design/` 옛 위치에 둡니다.
fn write_legacy(root: &Path, documents: &[&DocumentModel], library: Option<&ComponentLibrary>) {
    let mut states = Vec::new();
    for document in documents {
        states.extend(serialize_document(document).unwrap().to_dirty_states());
    }
    if let Some(library) = library {
        states.push(LogicalChunkState::Dirty {
            chunk_id: ChunkId::from_stable_id(sid(999)),
            kind: KIND_COMPONENT_LIBRARY,
            schema_version: 1,
            payload: library.encode(),
        });
    }
    let project = project_id(root).unwrap();
    let plan = build_save_plan(
        None,
        project,
        crate::migration::PRODUCT_SCHEMA_VERSION,
        &states,
        documents.iter().map(|d| d.document_id()).collect(),
    )
    .unwrap();
    run_save(
        root,
        &plan,
        &mut SavedGenerationState::new(None),
        &CancelToken::new(),
    )
    .unwrap();
    let cache = crate::cache::cache_dir(root);
    std::fs::create_dir_all(root.join("design")).unwrap();
    for name in ["current", "generations", "objects"] {
        std::fs::rename(cache.join(name), root.join("design").join(name)).unwrap();
    }
    std::fs::remove_dir_all(root.join(".stellar")).unwrap();
}

fn same(a: &DocumentModel, b: &DocumentModel) -> bool {
    documents::semantic(a).unwrap() == documents::semantic(b).unwrap()
}

fn run_git(gate: &GatedGitRunner, root: &Path, args: &[&str]) -> String {
    let output = gate.run(&argv(args.iter().copied()), root).unwrap();
    assert!(
        output.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// `design/` 옛 배치 파일(경로 순)과 bytes.
fn legacy_files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut pending = vec![root.join("design")];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let relative = path.strip_prefix(root).unwrap().to_str().unwrap();
            if path.is_dir() {
                pending.push(path);
            } else if crate::cache::is_legacy_cache_path(relative.as_bytes()) {
                files.insert(relative.to_owned(), std::fs::read(&path).unwrap());
            }
        }
    }
    files
}

/// Git이 추적하는 옛 chunk 프로젝트: 열기가 원본으로 바꾼 뒤에도 옛 배치(유일한 Git 원본)는 작업 트리에 그대로라
/// `commit -a`가 지우지 않습니다. index 정리(`untrack_legacy`)가 새 원본을 넣고 옛 경로를 빼면, 다음 commit이 될
/// index는 원본만 담고 stage하지 않은 변경은 없으며, 그 index를 새 폴더로 꺼내 열면 같은 의미입니다.
#[test]
fn converted_legacy_reaches_git_as_text_source_in_one_commit() {
    let gate = GatedGitRunner::new(
        test_git::hermetic_runner(test_git::system_git()),
        GitTrust::Trusted,
    );
    let temp = Temp::new("convert-git");
    let root = &temp.0;
    let (first, second, components) = (document(0), document(100), library());
    write_legacy(root, &[&first, &second], Some(&components));
    test_git::write_empty_repository(root);
    run_git(&gate, root, &["add", "-A"]);
    let legacy = legacy_files(root);
    assert!(legacy.contains_key("design/current"), "{:?}", legacy.keys());

    assert_eq!(observe(root).unwrap().plan, OpenPlan::Cache);
    // 변환한 원본은 아직 추적하지 않으므로, 추적하는 옛 배치가 한 byte도 바뀌지 않아야 `commit -a`가 지우지 않습니다.
    assert_eq!(legacy_files(root), legacy);

    let untracked = crate::cache::untrack_legacy(&gate, root).unwrap();
    assert!(untracked.iter().eq(legacy.keys()), "{untracked:?}");
    assert!(converted_marker(root).is_none());
    assert!(
        !root.join("design/current").exists(),
        "옛 배치를 cache로 옮김"
    );
    // 다음 commit이 될 index: HEAD가 없는 저장소라 index의 모든 경로가 `A `로 나옵니다. 옛 배치가 없고 새 원본이
    // 있으며, stage하지 않은 변경과 추적하지 않는 파일이 없습니다.
    let status = run_git(
        &gate,
        root,
        &["status", "--porcelain", "--untracked-files=all"],
    );
    let staged: Vec<&str> = status
        .lines()
        .map(|line| {
            line.strip_prefix("A  ")
                .unwrap_or_else(|| panic!("{status}"))
        })
        .collect();
    assert!(
        !staged
            .iter()
            .any(|path| crate::cache::is_legacy_cache_path(path.as_bytes())),
        "{status}"
    );
    assert!(
        staged.contains(&"design/documents.stellar.yaml"),
        "{status}"
    );
    assert!(
        staged
            .iter()
            .any(|path| path.starts_with("design/interfaces/")),
        "{status}"
    );
    // index를 새 폴더로 꺼내면(clone처럼, cache 없음) 원본만으로 같은 의미를 엽니다.
    let fresh = Temp::new("convert-git-fresh");
    let work = fresh.0.join("work");
    let prefix = format!("--prefix={}/", work.display());
    run_git(&gate, root, &["checkout-index", "-a", &prefix]);
    assert!(!crate::cache::has_legacy_layout(&work));
    let disk = observe(&work).unwrap();
    assert_eq!(disk.plan, OpenPlan::FromText);
    let files = disk.text.unwrap();
    let project = decode_source(&files).unwrap();
    assert!(same(&project.document, &first));
    assert_eq!(project.components.encode(), components.encode());
    assert!(same(
        &decode_extra_documents(&files, first.document_id()).unwrap()[0],
        &second
    ));
}

/// 손상된 cache chunk는 "fresh"로 답하지 않고 원본에서 다시 만들며, 원본은 바꾸지 않습니다.
#[test]
fn a_damaged_cache_is_rebuilt_from_the_text_source() {
    let temp = Temp::new("damaged-cache");
    let root = &temp.0;
    let model = document(0);
    write_legacy(root, &[&model], None);
    assert_eq!(observe(root).unwrap().plan, OpenPlan::Cache);
    let project = project_id(root).unwrap();
    let source = observe(root).unwrap().text.unwrap();
    assert_eq!(rebuild_from_text(root).unwrap(), Rebuild::Fresh);

    let mut pending = vec![crate::cache::cache_dir(root).join("objects")];
    let mut damaged = 0;
    while let Some(path) = pending.pop() {
        if path.is_dir() {
            pending.extend(std::fs::read_dir(path).unwrap().map(|e| e.unwrap().path()));
        } else {
            std::fs::write(path, b"damaged").unwrap();
            damaged += 1;
        }
    }
    assert!(damaged > 0);
    assert!(verify_current_cache(root, project).is_err());

    assert!(matches!(
        rebuild_from_text(root).unwrap(),
        Rebuild::Rebuilt { .. }
    ));
    verify_current_cache(root, project).unwrap();
    let after = observe(root).unwrap().text.unwrap();
    assert_eq!(after.files, source.files);
    assert!(same(&decode_source(&after).unwrap().document, &model));
}
