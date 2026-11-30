//! 창 열기의 원본·cache 정직성 시험(ADR-0152).
//!
//! - 원본에서 읽은 열기(cache 없음·원본이 앞섬)는 원본을 다시 인코딩·저장하지 않고 cache만 원본에서 다시 만듭니다
//!   (결정 6). 손으로 쓴 원본 bytes는 그대로입니다.
//! - cache가 손상됐으면 열기를 실패시키지 않고 원본에서 읽은 뒤 cache를 고칩니다(결정 1·2).
//! - 열기 전에 복구한 중단된 원본 저장을 알립니다(결정 5).

use super::test_fixtures::*;
use super::*;
use std::path::Path;
use stellar_commands::document::test_support::semantic_snapshot::model_snapshot_json;
use stellar_project::cache::verify_current_cache;
use stellar_project::document_io::session::{read_source, read_source_dir, read_stamp};
use stellar_storage::journal::RecoveryOutcome;

fn locks_of(locks: &TempDir) -> LockDir {
    let dir = locks.path().to_path_buf();
    LockDir::new(move || Ok(dir.clone()))
}

fn open(project: &TempDir, locks: &TempDir, n: u64) -> ProjectWindowSession {
    ProjectWindowSession::load_with_lock_dir(identity(project.path()), window(n), locks_of(locks))
        .unwrap()
}

fn json(session: &ProjectWindowSession) -> String {
    model_snapshot_json(session.document().unwrap().model()).unwrap()
}

/// 원본과 cache가 stamp 짝인지.
fn stamped(root: &Path) -> bool {
    let current = read_current_pointer(root).unwrap();
    read_stamp(root)
        == Some(Stamp {
            source: read_source(root).unwrap().unwrap().base.digest(),
            manifest: current,
        })
}

/// `design/` 아래 원본 파일 bytes.
fn source_bytes(root: &Path) -> BTreeMap<String, String> {
    read_source_dir(&root.join("design")).unwrap()
}

fn view_file(root: &Path) -> std::path::PathBuf {
    let view = source_bytes(root)
        .into_keys()
        .find(|path| path.starts_with("pages/"))
        .unwrap();
    root.join("design").join(view)
}

/// 텍스트 원본 프로젝트(chunk 프로젝트를 한 번 열어 원본으로 옮김)와 그 문서 내용.
fn text_project(tag: &str, locks: &TempDir) -> (TempDir, String) {
    let project = saved_project(tag);
    let a = open(&project, locks, 1);
    let expected = json(&a);
    drop(a);
    assert!(read_source(project.path()).unwrap().is_some());
    (project, expected)
}

#[test]
fn opening_from_the_text_rebuilds_only_the_cache_and_keeps_hand_written_source_bytes() {
    // clone 직후(cache 없음)에 손으로 쓴 같은 뜻의 다른 표기가 있어도, 열기는 원본을 다시 인코딩해 쓰지 않습니다.
    let locks = TempDir::new("open-from-text-locks");
    let (project, expected) = text_project("open-from-text", &locks);
    let view = view_file(project.path());
    let text = std::fs::read_to_string(&view).unwrap();
    assert!(text.contains("visible: \"true\""));
    std::fs::write(
        &view,
        text.replacen("visible: \"true\"", "visible: true", 1),
    )
    .unwrap();
    std::fs::remove_dir_all(project.path().join(".stellar")).unwrap();
    let before = source_bytes(project.path());

    let a = open(&project, &locks, 2);
    assert_eq!(a.open_plan(), OpenPlan::FromText);
    assert!(!a.reconcile_pending(), "열기 맞춤 쓰기가 끝남");
    assert!(!a.has_unsaved_changes());
    assert_eq!(json(&a), expected);
    assert_eq!(source_bytes(project.path()), before, "원본 bytes 그대로");
    assert!(stamped(project.path()), "cache와 원본이 짝");
    let loaded = verify_current_cache(project.path(), project_id()).unwrap();
    assert_eq!(a.loaded_generation(), Some(&loaded));
    drop(a);

    let b = open(&project, &locks, 3);
    assert_eq!(b.open_plan(), OpenPlan::Cache);
    assert_eq!(json(&b), expected);
    assert_eq!(source_bytes(project.path()), before);
}

#[test]
fn a_save_after_opening_from_the_text_writes_on_the_rebuilt_cache() {
    // 다시 만든 cache가 다음 저장의 base입니다(작업 문서 chunk를 차지함).
    let locks = TempDir::new("open-from-text-save-locks");
    let (project, _) = text_project("open-from-text-save", &locks);
    std::fs::remove_dir_all(project.path().join(".stellar")).unwrap();
    let mut a = open(&project, &locks, 2);
    let generation = a.generation_number();
    a.apply(&rename(a.document().unwrap(), 5, 11, "저장"), 0)
        .unwrap();
    let outcome = a.save_now().unwrap();
    assert!(outcome.written);
    assert_eq!(a.generation_number(), generation + 1);
    assert!(stamped(project.path()));
    drop(a);
    let b = open(&project, &locks, 3);
    assert_eq!(b.open_plan(), OpenPlan::Cache);
    assert_eq!(
        b.document()
            .unwrap()
            .model()
            .record(sid(11))
            .unwrap()
            .display_name,
        "저장"
    );
}

fn cache_files(root: &Path, dir: &str) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.join(".stellar/cache/chunks").join(dir)];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

#[test]
fn opening_over_a_damaged_cache_reads_the_source_and_repairs_the_cache() {
    // ADR-0059 결정 3: 원본이 있으면 cache 손상은 다시 만드는 것으로 복구합니다. 사용자가 .stellar/cache를 지우지 않아도
    // 됩니다.
    for damage in ["pointer", "missing-chunk", "manifest", "flipped-chunk"] {
        let locks = TempDir::new("open-damaged-locks");
        let (project, expected) = text_project("open-damaged", &locks);
        let root = project.path();
        match damage {
            "pointer" => std::fs::write(
                stellar_storage::generation::current::current_pointer_path(root),
                b"garbage\n",
            )
            .unwrap(),
            "missing-chunk" => std::fs::remove_file(&cache_files(root, "objects")[0]).unwrap(),
            "manifest" => {
                for manifest in cache_files(root, "generations") {
                    let mut bytes = std::fs::read(&manifest).unwrap();
                    bytes.push(b'x');
                    std::fs::write(&manifest, bytes).unwrap();
                }
            }
            _ => {
                let largest = cache_files(root, "objects")
                    .into_iter()
                    .max_by_key(|path| std::fs::metadata(path).unwrap().len())
                    .unwrap();
                let mut bytes = std::fs::read(&largest).unwrap();
                let middle = bytes.len() / 2;
                bytes[middle] ^= 0xff;
                std::fs::write(&largest, bytes).unwrap();
            }
        }
        let before = source_bytes(root);
        let a =
            ProjectWindowSession::load_with_lock_dir(identity(root), window(2), locks_of(&locks))
                .unwrap_or_else(|error| panic!("{damage}: {error}"));
        assert_eq!(a.open_plan(), OpenPlan::FromText, "{damage}");
        assert!(a.cache_damage().is_some(), "{damage}: 손상 이유");
        assert_eq!(json(&a), expected, "{damage}");
        assert!(!a.reconcile_pending(), "{damage}: cache를 고침");
        assert_eq!(source_bytes(root), before, "{damage}: 원본 그대로");
        assert!(
            verify_current_cache(root, project_id()).is_ok(),
            "{damage}: 고친 cache는 모든 chunk가 온전"
        );
        assert!(stamped(root), "{damage}");
        drop(a);
        let b = open(&project, &locks, 3);
        assert_eq!(b.open_plan(), OpenPlan::Cache, "{damage}");
        assert_eq!(b.cache_damage(), None, "{damage}");
        assert_eq!(json(&b), expected, "{damage}");
    }
}

#[test]
fn opening_reports_an_interrupted_save_it_could_not_judge() {
    // ADR-0152 결정 5: 판정하지 못한 대상(중단 뒤 외부 편집)은 건드리지 않고, 열기가 그 거래를 알립니다.
    let locks = TempDir::new("open-quarantine-locks");
    let (project, _) = text_project("open-quarantine", &locks);
    let target = "design/document.stellar.yaml";
    let path = project.path().join(target);
    let old = std::fs::read(&path).unwrap();
    let new = [old.clone(), b"# new\n".to_vec()].concat();
    let edited = [old.clone(), b"# hand edit\n".to_vec()].concat();
    let tx = project.path().join(".stellar/journal/tx-0abd");
    std::fs::create_dir_all(tx.join("orig")).unwrap();
    std::fs::create_dir_all(tx.join("new")).unwrap();
    std::fs::write(tx.join("orig/0"), &old).unwrap();
    std::fs::write(tx.join("new/0"), &new).unwrap();
    std::fs::write(
        tx.join("manifest"),
        format!(
            "stellar-journal 1\ntx 0abd\nwrite {} {} {} {} {target}\n",
            ContentHash::compute(&old),
            old.len(),
            ContentHash::compute(&new),
            new.len()
        ),
    )
    .unwrap();
    std::fs::write(&path, &edited).unwrap();
    let a = open(&project, &locks, 2);
    assert_eq!(std::fs::read(&path).unwrap(), edited, "외부 편집 그대로");
    let recovered = a.recovered_saves();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].id, "0abd");
    assert!(matches!(
        &recovered[0].outcome,
        RecoveryOutcome::Quarantined { conflicts } if conflicts == &[target.to_owned()]
    ));
    assert!(project
        .path()
        .join(".stellar/journal/quarantine-0abd")
        .is_dir());
}
