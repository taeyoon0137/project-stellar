//! 테스트 전용 프로젝트 fixture 생성기. 프로덕션 경로에서 사용하지 않습니다.
//!
//! `stellar-ops`의 단위 테스트와, `stellar-ops`·diagnostics에만 의존할 수 있는 상위 도구
//! (`stellar-cli`, ADR-0005 §8)의 통합 테스트가 같은 fixture를 만들도록 `test-support` feature로
//! 노출합니다. 다른 crate는 `[dev-dependencies]`에서만 켭니다.
#![cfg(any(test, feature = "test-support"))]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use stellar_document::definitions::{DocumentDefinition, PageDefinition, ViewDefinition};
use stellar_document::fragment::FragmentPayload;
use stellar_document::frame::FramePayload;
use stellar_document::model::DocumentModel;
use stellar_document::records::{NodePayload, NodeRecord};
use stellar_document::text::{Paragraph, StyleRun, TextPayload, TextRange};
use stellar_project::document_io::serialize::serialize_document;
use stellar_project::identity::parse_project_id;
use stellar_project::scaffold::write_default_scaffold;
use stellar_storage::generation::loader::load_current_generation;
use stellar_storage::hash::ContentHash;
use stellar_storage::save::cancel::{run_save, CancelToken};
use stellar_storage::save::commit::SavedGenerationState;
use stellar_storage::save::plan::build_save_plan;

use crate::core_types::ids::StableId;
use crate::core_types::order_key::OrderKey;
use crate::core_types::text::UserText;

/// fixture 프로젝트의 `project.id`.
pub const PROJECT_ID_TEXT: &str = "0195c530-3acd-7bc1-8414-c213f61cb965";

/// 테스트 무작위 문서 생성기(VI.10.5) 재노출.
pub use stellar_document::test_support::random_document::random_valid_document;

/// 문서 모델 타입 재노출(fixture 작성용).
pub use stellar_document::model::DocumentModel as FixtureDocument;
/// 테스트에서 실제 새 문서와 같은 영속 스타일 표를 구성합니다.
pub use stellar_document::text_styles::DocumentTextStyles;

/// 테스트 임시 디렉터리(drop 시 삭제).
#[derive(Debug)]
pub struct TempDir {
    /// 디렉터리 경로.
    pub path: PathBuf,
}

impl TempDir {
    /// 프로세스·호출마다 고유한 빈 디렉터리를 만듭니다.
    pub fn new(label: &str) -> TempDir {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "stellar-ops-fixture-{label}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("임시 디렉터리 생성");
        TempDir { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// fixture 프로젝트 id.
pub fn project_id() -> StableId {
    parse_project_id(PROJECT_ID_TEXT).expect("fixture project id")
}

/// 기본 scaffold(IV.4.3)와 빈 `.git` 디렉터리를 만듭니다(저장된 generation 없음).
pub fn scaffold_project(root: &Path) {
    std::fs::create_dir_all(root).expect("root 생성");
    write_default_scaffold(root, "Fixture", PROJECT_ID_TEXT).expect("scaffold");
    std::fs::create_dir_all(root.join(".git")).expect(".git 생성");
}

/// 문서 하나를 제품 저장 순서(텍스트 원본 → chunk cache → stamp, ADR-0088·ADR-0113·ADR-0122)로 저장합니다.
///
/// chunk cache는 Git 밖(`.stellar/cache/chunks/`)이라 Git이 담는 것은 텍스트 원본뿐입니다. 저장한 프로젝트를 Git에
/// commit해 semantic Git·병합을 시험하는 fixture는 이 helper를 씁니다([`save_documents`]는 cache만 씀).
pub fn save_text_document(root: &Path, model: &DocumentModel) {
    use stellar_project::document_io::component_source::read_project_library;
    use stellar_project::document_io::session::{
        commit, decode_source, read_source, read_source_dir, write_stamp, SourceBase,
        SourceLibrary, Stamp,
    };
    use stellar_project::path_resolver::ExternalAccess;
    // 문서 밖 의미(컴포넌트·token·이미지)는 이미 있는 원본(없으면 컴포넌트 원본 파일)에서 이어 받습니다.
    let (base, library) = match read_source(root).expect("원본 읽기") {
        Some(files) => (
            files.base.clone(),
            SourceLibrary::split(decode_source(&files).expect("원본 해석")).1,
        ),
        None => {
            let design = root.join("design");
            let existing = if design.is_dir() {
                read_source_dir(&design).expect("design 읽기")
            } else {
                BTreeMap::new()
            };
            let (components, _) =
                read_project_library(root, ExternalAccess::MetadataOnly).expect("컴포넌트 원본");
            (
                SourceBase::of(&existing),
                SourceLibrary {
                    components,
                    ..SourceLibrary::default()
                },
            )
        }
    };
    let records = model.to_records().expect("records");
    let (mut copy, _) = DocumentModel::from_records(records).expect("model");
    copy.replace_context(model.context().live(model));
    let written = commit(root, &base, &library.join(copy)).expect("원본 저장");
    save_documents(root, &[model]);
    let manifest =
        stellar_storage::generation::current::read_current_pointer(root).expect("pointer");
    write_stamp(
        root,
        &Stamp {
            source: written.base.digest(),
            manifest,
        },
    )
    .expect("stamp");
}

/// 문서들을 실제 저장 파이프라인(V.5)으로 current generation 위에 저장합니다.
///
/// 주어진 문서가 새 generation의 문서 전체가 됩니다.
pub fn save_documents(root: &Path, documents: &[&DocumentModel]) {
    let base = load_current_generation(root, project_id()).ok();
    let serialized: Vec<_> = documents
        .iter()
        .map(|model| serialize_document(model).expect("serialize"))
        .collect();
    let states: Vec<_> = serialized
        .iter()
        .flat_map(|d| d.to_dirty_states())
        .collect();
    let roots = serialized.iter().map(|d| d.document_id).collect();
    let plan = build_save_plan(base.as_ref(), project_id(), 1, &states, roots).expect("plan");
    let mut memory = SavedGenerationState::new(
        base.as_ref()
            .map(|b| (b.manifest.generation, b.manifest_hash)),
    );
    run_save(root, &plan, &mut memory, &CancelToken::new()).expect("save");
}

/// 디렉터리 아래 모든 파일의 (상대 경로 → content hash). 실행 전후 비교로 "파일 변경 0"을 검사합니다.
pub fn file_digest(root: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                stack.push(path);
            } else if let Ok(bytes) = std::fs::read(&path) {
                let relative = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(relative, ContentHash::compute(&bytes).to_string());
            }
        }
    }
    out
}

/// 대형 문서 fixture: View 하나의 root Frame 아래 Frame group(group당 Fragment 최대 499개)으로
/// 정확히 `node_count`개 node를 만듭니다(`node_count >= 1`).
pub fn large_document(node_count: usize) -> DocumentModel {
    const GROUP: usize = 500;
    let id = |n: u64| StableId::new_v7(1_900_000_000_000 + n, 0x0123, n);
    let document_id = id(1);
    let view_id = id(2);
    let page_id = id(3);
    let root = id(4);
    let mut definition = DocumentDefinition::new(document_id, "Large".to_string());
    let mut page = PageDefinition::new(page_id, "Page".to_string());
    page.add_view(ViewDefinition::new(view_id, "View".to_string(), root))
        .expect("view");
    definition.add_page(page).expect("page");
    let mut model = DocumentModel::new(definition);
    let record =
        |id: StableId, parent: Option<StableId>, order_key: OrderKey, payload| NodeRecord {
            id,
            parent,
            order_key,
            visible: true,
            locked: false,
            display_name: String::new(),
            payload,
        };
    model
        .insert_node(record(
            root,
            None,
            OrderKey::between(None, None),
            NodePayload::Frame(FramePayload::default()),
        ))
        .expect("root");
    let remaining = node_count.saturating_sub(1);
    let groups = remaining.div_ceil(GROUP);
    let group_keys = OrderKey::evenly_spaced(groups);
    let mut next = 100u64;
    let mut created = 1usize;
    for group_key in group_keys {
        if created >= node_count {
            break;
        }
        let group = id(next);
        next += 1;
        model
            .insert_node(record(
                group,
                Some(root),
                group_key,
                NodePayload::Frame(FramePayload::default()),
            ))
            .expect("group");
        created += 1;
        let children = (node_count - created).min(GROUP - 1);
        for key in OrderKey::evenly_spaced(children) {
            model
                .insert_node(record(
                    id(next),
                    Some(group),
                    key,
                    NodePayload::Fragment(FragmentPayload),
                ))
                .expect("fragment");
            next += 1;
            created += 1;
        }
    }
    model
}

/// 첫 잎 node(자식이 없는 첫 자식 node)를 `edit`으로 고친 문서(병합 시험용, View 원본 줄 변경).
pub fn edited_first_leaf(
    model: &DocumentModel,
    edit: impl FnOnce(&mut NodeRecord),
) -> DocumentModel {
    let mut records = model.to_records().expect("records");
    let parents: std::collections::BTreeSet<StableId> = records
        .nodes
        .iter()
        .filter_map(|node| node.parent)
        .collect();
    let leaf = records
        .nodes
        .iter_mut()
        .find(|node| node.parent.is_some() && !parents.contains(&node.id))
        .expect("leaf");
    edit(leaf);
    let (mut copy, _) = DocumentModel::from_records(records).expect("model");
    copy.replace_context(model.context().live(model));
    copy
}

/// 첫 잎 node를 지우고 같은 부모 아래 새 Fragment(다른 node보다 큰 id, 형제 끝 순서)를 더한 문서(병합 시험용). View
/// 원본에서는 node 항목 하나가 빠지고 목록 끝에 항목 하나가 붙습니다.
pub fn replaced_first_leaf(model: &DocumentModel) -> DocumentModel {
    let mut records = model.to_records().expect("records");
    let parents: std::collections::BTreeSet<StableId> = records
        .nodes
        .iter()
        .filter_map(|node| node.parent)
        .collect();
    let at = records
        .nodes
        .iter()
        .position(|node| node.parent.is_some() && !parents.contains(&node.id))
        .expect("leaf");
    let leaf = records.nodes.remove(at);
    let last = records
        .nodes
        .iter()
        .filter(|node| node.parent == leaf.parent)
        .map(|node| node.order_key.clone())
        .max();
    records.nodes.push(NodeRecord {
        id: StableId::new_v7(2_100_000_000_000, 0x0789, 1),
        parent: leaf.parent,
        order_key: OrderKey::between(last.as_ref(), None),
        visible: true,
        locked: false,
        display_name: leaf.display_name.clone(),
        payload: NodePayload::Fragment(FragmentPayload),
    });
    let (mut copy, _) = DocumentModel::from_records(records).expect("model");
    copy.replace_context(model.context().live(model));
    copy
}

/// 단일 View의 Text 원본 왕복 fixture. Unicode와 비정규화된 run 순서를 보존해야 합니다.
pub fn text_document() -> DocumentModel {
    let mut records = large_document(4).to_records().expect("records");
    let node = records.nodes.last_mut().expect("text leaf");
    node.display_name = "TextFixture".into();
    node.payload = NodePayload::Text(
        TextPayload::new(
            UserText::new("Original 한글 e\u{301} 👩‍💻\nsecond line\r\n"),
            vec![
                Paragraph { style: 17 },
                Paragraph { style: 0 },
                Paragraph { style: u32::MAX },
            ],
            vec![
                StyleRun {
                    range: TextRange::new(8, 12).unwrap(),
                    style: 91,
                },
                StyleRun {
                    range: TextRange::new(0, 10).unwrap(),
                    style: 3,
                },
                StyleRun {
                    range: TextRange::new(5, 5).unwrap(),
                    style: u32::MAX,
                },
            ],
        )
        .expect("text payload"),
    );
    DocumentModel::from_records(records)
        .expect("text document")
        .0
}

/// 저장 View 고정 Frame HTML+CSS fixture.
pub mod web_frame;

/// 저장 View PNG 내보내기 fixture(ADR-0116).
pub use crate::export_png::fixture as export_png;

/// 임시 fixture의 기존 신뢰 등록을 준비하는 타입. 제품 API에는 재노출하지 않습니다.
pub use stellar_project::{identity::ProjectIdentity, trust_store::FileTrustStore};

/// 임시 신뢰 저장소에서 루트로 프로젝트를 선택합니다(전역 환경 변수 변경 없이 cache 검증).
pub fn select_trusted_project(
    root: &Path,
    data: PathBuf,
) -> Result<crate::trusted::TrustedProject, crate::trusted::TrustedReadError> {
    crate::trusted::TrustedProject::select_in(root, data)
}
