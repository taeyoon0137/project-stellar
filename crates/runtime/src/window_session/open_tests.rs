//! 창 열기의 원본·cache 정직성 시험(ADR-0152).
//!
//! - 원본에서 읽은 열기(cache 없음·원본이 앞섬)는 원본을 다시 인코딩·저장하지 않고 cache만 원본에서 다시 만듭니다
//!   (결정 6). 손으로 쓴 원본 bytes는 그대로입니다.
//! - cache가 손상됐으면 열기를 실패시키지 않고 원본에서 읽은 뒤 cache를 고칩니다(결정 1·2). chunk header의 kind 필드
//!   손상도 고치고, 그 뒤 저장이 막히지 않습니다.
//! - cache가 원본보다 앞서 손상됐으면 원본으로 대신 열지 않습니다. 원본에서 똑같이 만들 수 있는 손상만 고치고 cache의
//!   편집으로 엽니다(결정 1·2).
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

/// chunk header의 kind 필드 첫 byte 위치(magic 8 + format version 4). payload hash가 덮지 않는 자리입니다.
const KIND_OFFSET: usize = 12;

fn largest_chunk(root: &Path) -> std::path::PathBuf {
    cache_files(root, "objects")
        .into_iter()
        .max_by_key(|path| std::fs::metadata(path).unwrap().len())
        .unwrap()
}

fn flip(path: &Path, offset: Option<usize>) {
    let mut bytes = std::fs::read(path).unwrap();
    let at = offset.unwrap_or(bytes.len() / 2);
    bytes[at] ^= 0xff;
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn opening_over_a_damaged_cache_reads_the_source_and_repairs_the_cache() {
    // ADR-0059 결정 3: 원본이 있으면 cache 손상은 다시 만드는 것으로 복구합니다. 사용자가 .stellar/cache를 지우지 않아도
    // 됩니다.
    for damage in [
        "pointer",
        "missing-chunk",
        "manifest",
        "flipped-chunk",
        "kind-flipped-chunk",
    ] {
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
            "kind-flipped-chunk" => flip(&largest_chunk(root), Some(KIND_OFFSET)),
            _ => flip(&largest_chunk(root), None),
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

#[test]
fn a_save_after_opening_over_a_kind_flipped_chunk_is_not_blocked() {
    // 반박 검토 재현: kind 필드 byte 하나가 뒤집힌 chunk 때문에 열기 맞춤 쓰기가 "불변성 위반"으로 실패하고, 옛 cache도
    // 읽지 못해 base가 없어 다음 저장이 거부되던 일. 지금은 그 파일을 격리하고 고치므로 편집을 저장할 수 있습니다.
    let locks = TempDir::new("open-kind-save-locks");
    let (project, _) = text_project("open-kind-save", &locks);
    let root = project.path();
    flip(&largest_chunk(root), Some(KIND_OFFSET));
    let mut a = open(&project, &locks, 2);
    assert!(a.cache_damage().is_some());
    assert!(!a.reconcile_pending(), "열기 맞춤 쓰기가 끝남");
    assert!(
        stellar_project::cache::quarantine_count(root) >= 1,
        "손상 파일 격리"
    );
    a.apply(&rename(a.document().unwrap(), 5, 11, "저장됨"), 0)
        .unwrap();
    assert!(a.save_now().unwrap().written);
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
        "저장됨"
    );
}

/// CLI·MCP의 chunk 전용 쓰기처럼 cache에만 node 이름 바꾸기를 씁니다(원본·stamp 그대로라 Forward).
fn rename_in_cache_only(root: &Path, node: u64, name: &str) {
    let loaded = load_current_generation(root, project_id()).unwrap();
    let lazy = LazyGeneration::open(root, project_id(), &mut NoopRecorder).unwrap();
    let document = lazy.manifest().root_document_ids[0];
    let model = load_document_from_generation(&lazy, document, &mut NoopRecorder)
        .unwrap()
        .model;
    let mut records = model.to_records().unwrap();
    records
        .nodes
        .iter_mut()
        .find(|record| record.id == sid(node))
        .unwrap()
        .display_name = name.into();
    let (mut edited, _) = DocumentModel::from_records(records).unwrap();
    edited.replace_context(model.context().live(&model));
    let states = stellar_project::document_io::serialize::serialize_document(&edited)
        .unwrap()
        .to_dirty_states();
    let plan = build_save_plan(
        Some(&loaded),
        project_id(),
        loaded.manifest.schema_version,
        &states,
        loaded.manifest.root_document_ids.clone(),
    )
    .unwrap();
    run_save(
        root,
        &plan,
        &mut SavedGenerationState::new(Some((loaded.manifest.generation, loaded.manifest_hash))),
        &CancelToken::new(),
    )
    .unwrap();
    assert_eq!(
        stellar_project::document_io::session::observe(root)
            .unwrap()
            .plan,
        OpenPlan::Forward
    );
}

/// current generation의 chunk 파일 가운데 원본에서 같은 주소(hash·kind)를 만들 수 있는지(`reproducible`)로 고른 것.
fn chunk_file(root: &Path, reproducible: bool) -> std::path::PathBuf {
    let source =
        stellar_project::cache::SourceChunks::from_source(&read_source(root).unwrap().unwrap())
            .unwrap();
    let loaded = load_current_generation(root, project_id()).unwrap();
    let pointer = loaded
        .manifest
        .chunk_pointers
        .iter()
        .find(|pointer| {
            source
                .payload(&pointer.content_hash, pointer.kind)
                .is_some()
                == reproducible
        })
        .expect("고를 chunk");
    root.join(
        stellar_storage::chunk::path::ChunkObjectPath::for_hash(&pointer.content_hash)
            .to_relative_path(),
    )
}

#[test]
fn opening_an_ahead_cache_repairs_reproducible_damage_and_keeps_its_edits() {
    // cache에만 있는 편집이 있으면 원본으로 대신 열지 않습니다. 원본에서 똑같이 만들 수 있는 손상은 고친 뒤 cache의 편집으로
    // 엽니다(열기 맞춤 쓰기가 그 편집을 원본에 옮김).
    let locks = TempDir::new("open-ahead-repair-locks");
    let (project, _) = text_project("open-ahead-repair", &locks);
    let root = project.path();
    rename_in_cache_only(root, 11, "앞선 편집");
    let current = read_current_pointer(root).unwrap();
    flip(&chunk_file(root, true), None);

    let a = open(&project, &locks, 2);
    assert_eq!(a.open_plan(), OpenPlan::Forward);
    assert_eq!(
        a.document()
            .unwrap()
            .model()
            .record(sid(11))
            .unwrap()
            .display_name,
        "앞선 편집"
    );
    assert!(stellar_project::cache::quarantine_count(root) >= 1);
    assert!(read_source(root)
        .unwrap()
        .unwrap()
        .files
        .values()
        .any(|text| text.contains("앞선 편집")));
    drop(a);
    // cache의 편집을 원본에 옮겼으므로 cache는 같은 세대 그대로 원본과 짝입니다.
    assert_eq!(read_current_pointer(root).unwrap(), current);
    assert!(stamped(root));
    assert!(verify_current_cache(root, project_id()).is_ok());
}

#[test]
fn opening_an_ahead_cache_with_unreproducible_damage_refuses_without_writing() {
    // cache에만 있는 편집을 담은 chunk가 손상되면 원본으로 고칠 수 없습니다. 원본의 옛 내용으로 열어 편집을 지우지 않고
    // 알립니다. cache는 그대로 둡니다.
    let locks = TempDir::new("open-ahead-refuse-locks");
    let (project, _) = text_project("open-ahead-refuse", &locks);
    let root = project.path();
    rename_in_cache_only(root, 11, "앞선 편집");
    let current = read_current_pointer(root).unwrap();
    let stamp = read_stamp(root);
    let damaged = chunk_file(root, false);
    flip(&damaged, None);
    let bytes = std::fs::read(&damaged).unwrap();
    let source = source_bytes(root);

    let Err(error) =
        ProjectWindowSession::load_with_lock_dir(identity(root), window(2), locks_of(&locks))
    else {
        panic!("열지 않음");
    };
    assert!(
        matches!(error, WindowSessionLoadError::CacheAhead(_)),
        "{error}"
    );
    assert_eq!(
        error.to_string().matches("--discard-cache-edits").count(),
        1,
        "편집을 버리는 길은 한 번만 안내: {error}"
    );
    assert_eq!(read_current_pointer(root).unwrap(), current);
    assert_eq!(read_stamp(root), stamp);
    assert_eq!(std::fs::read(&damaged).unwrap(), bytes);
    assert_eq!(source_bytes(root), source);
    assert_eq!(stellar_project::cache::quarantine_count(root), 0);
}

#[test]
fn a_failed_open_fit_write_over_a_damaged_paired_cache_does_not_block_saves() {
    // 열기 맞춤 쓰기가 실패하고(여기서는 다른 writer가 저장 잠금을 쥠) 옛 cache의 이 문서도 손상으로 읽을 수 없어도, cache가
    // 원본과 짝이면 current manifest를 base로 두어 다음 저장이 "다른 writer가 바꿈"으로 거부되지 않습니다.
    let locks = TempDir::new("open-fit-fail-locks");
    let (project, _) = text_project("open-fit-fail", &locks);
    let root = project.path();
    flip(&largest_chunk(root), None);
    let held = SaveLock::for_identity(locks.path(), &identity(root)).unwrap();
    let mut a = open(&project, &locks, 2);
    assert!(a.reconcile_pending(), "열기 맞춤 쓰기 실패");
    assert_eq!(
        a.loaded_generation().map(|loaded| loaded.manifest_hash),
        Some(read_current_pointer(root).unwrap()),
        "짝인 current manifest가 base"
    );
    drop(held);
    a.apply(&rename(a.document().unwrap(), 5, 11, "저장됨"), 0)
        .unwrap();
    assert!(a.save_now().unwrap().written);
    drop(a);
    let b = open(&project, &locks, 3);
    assert_eq!(
        b.document()
            .unwrap()
            .model()
            .record(sid(11))
            .unwrap()
            .display_name,
        "저장됨"
    );
}

#[test]
fn a_save_without_a_current_pointer_numbers_past_leftover_generations() {
    // 겹침 검증 재현: current pointer가 없고 옛 manifest가 남은 상태에서 연 창의 열기 맞춤 쓰기가 실패하면(여기서는 다른
    // writer가 저장 잠금을 쥠), 다음 저장이 저장 경로로 cache를 원본에서 다시 만들며 번호 1을 썼습니다. 다음 pointer 손상 때
    // 남은 옛 manifest가 새 stamp보다 번호가 커서 cache에만 있는 편집으로 보였고, 열기가 pointer를 그 옛 generation으로
    // 되돌려 창에서 저장한 편집이 원본에서 사라졌습니다. base 없이 쓰는 저장도 남은 manifest보다 큰 번호를 씁니다
    // (ADR-0152 결정 1).
    let locks = TempDir::new("leftover-numbering-locks");
    let (project, _) = text_project("leftover-numbering", &locks);
    let root = project.path();
    let mut a = open(&project, &locks, 2);
    for (command, name) in [(5, "하나"), (6, "둘"), (7, "셋")] {
        a.apply(&rename(a.document().unwrap(), command, 11, name), 0)
            .unwrap();
        assert!(a.save_now().unwrap().written);
    }
    let leftover = a.generation_number();
    drop(a);
    let pointer = stellar_storage::generation::current::current_pointer_path(root);
    std::fs::remove_file(&pointer).unwrap();

    let held = SaveLock::for_identity(locks.path(), &identity(root)).unwrap();
    let mut b = open(&project, &locks, 3);
    assert_eq!(b.open_plan(), OpenPlan::FromText);
    assert!(b.reconcile_pending(), "열기 맞춤 쓰기 실패");
    assert!(b.loaded_generation().is_none(), "base로 삼을 cache 없음");
    assert!(b.pending_rebuild.is_some());
    drop(held);
    b.apply(&rename(b.document().unwrap(), 8, 11, "창 편집"), 0)
        .unwrap();
    assert!(b.save_now().unwrap().written);
    assert!(b.pending_rebuild.is_none(), "저장이 cache를 맞춤");
    assert!(
        b.generation_number() > leftover,
        "{} > {leftover}",
        b.generation_number()
    );
    assert!(stamped(root));
    drop(b);

    // pointer가 손상돼도 남은 옛 manifest는 stamp보다 옛 번호라 앞선 cache로 보지 않고 원본에서 엽니다.
    std::fs::write(&pointer, b"garbage\n").unwrap();
    assert_eq!(
        stellar_project::document_io::session::observe(root)
            .unwrap()
            .plan,
        OpenPlan::FromText
    );
    let c = open(&project, &locks, 4);
    assert_eq!(c.open_plan(), OpenPlan::FromText);
    assert_eq!(
        c.document()
            .unwrap()
            .model()
            .record(sid(11))
            .unwrap()
            .display_name,
        "창 편집"
    );
    drop(c);
    assert!(read_source(root)
        .unwrap()
        .unwrap()
        .files
        .values()
        .any(|text| text.contains("창 편집")));
}

#[test]
fn opening_an_ahead_cache_with_an_unreadable_pointer_restores_it_and_keeps_its_edits() {
    // 반박 검토 재현: cache에만 편집이 있는데 current pointer가 손상되면, 고치기 전에는 원본(옛 내용)으로 열고 열기 맞춤
    // 쓰기가 원본에서 cache를 다시 만들어 그 편집을 조용히 지웠습니다. 원본이 stamp와 같고 stamp보다 새 generation이
    // 남았으면 cache가 앞선 것이므로, 원본으로 열지 않고 pointer를 그 generation으로 되돌린 뒤 cache의 편집으로 엽니다.
    let locks = TempDir::new("open-ahead-pointer-locks");
    let (project, _) = text_project("open-ahead-pointer", &locks);
    let root = project.path();
    rename_in_cache_only(root, 11, "앞선 편집");
    let ahead = read_current_pointer(root).unwrap();
    std::fs::write(
        stellar_storage::generation::current::current_pointer_path(root),
        b"garbage\n",
    )
    .unwrap();
    let observed = stellar_project::document_io::session::observe(root).unwrap();
    assert_eq!(observed.plan, OpenPlan::Forward);
    assert_eq!(observed.current, None);

    let a = open(&project, &locks, 2);
    assert_eq!(a.open_plan(), OpenPlan::Forward);
    assert_eq!(
        a.document()
            .unwrap()
            .model()
            .record(sid(11))
            .unwrap()
            .display_name,
        "앞선 편집"
    );
    assert!(
        stellar_project::cache::quarantine_count(root) >= 1,
        "읽을 수 없던 pointer 격리"
    );
    assert!(read_source(root)
        .unwrap()
        .unwrap()
        .files
        .values()
        .any(|text| text.contains("앞선 편집")));
    drop(a);
    assert_eq!(read_current_pointer(root).unwrap(), ahead, "pointer 되돌림");
    assert!(stamped(root));
    assert!(verify_current_cache(root, project_id()).is_ok());
}

#[test]
fn opening_an_ahead_cache_while_another_writer_holds_the_lock_does_not_say_to_discard_edits() {
    // 반박 검토 재현: 원본에서 고칠 수 있는 손상인데 다른 writer가 저장 잠금을 잠시 쥐고 있으면, 고치기 전에는 편집을 버리는
    // `--discard-cache-edits`만 안내했습니다. 지금은 잠금을 잠시 기다리고, 그래도 못 잡으면 다시 열라고만 알립니다.
    let locks = TempDir::new("open-ahead-busy-locks");
    let (project, _) = text_project("open-ahead-busy", &locks);
    let root = project.path();
    rename_in_cache_only(root, 11, "앞선 편집");
    flip(&chunk_file(root, true), None);
    let held = SaveLock::for_identity(locks.path(), &identity(root)).unwrap();
    let Err(error) =
        ProjectWindowSession::load_with_lock_dir(identity(root), window(2), locks_of(&locks))
    else {
        panic!("잠금을 쥔 동안 열지 않음");
    };
    assert!(
        matches!(
            error,
            WindowSessionLoadError::CacheRepair { busy: true, .. }
        ),
        "{error}"
    );
    assert!(
        !error.to_string().contains("--discard-cache-edits"),
        "{error}"
    );

    // 잠금이 기다리는 사이 풀리면 고친 뒤 cache의 편집으로 엽니다.
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        drop(held);
    });
    let a = open(&project, &locks, 3);
    release.join().unwrap();
    assert_eq!(a.open_plan(), OpenPlan::Forward);
    assert_eq!(
        a.document()
            .unwrap()
            .model()
            .record(sid(11))
            .unwrap()
            .display_name,
        "앞선 편집"
    );
}

#[test]
fn a_save_on_a_paired_base_after_removing_a_view_leaves_no_chunk_of_that_view() {
    // 반박 검토 재현: 열기 맞춤 쓰기가 실패해 짝인 current manifest를 base로 둘 때 작업 문서가 차지한 chunk를 비워 두면,
    // View를 지운 저장이 그 View의 chunk를 다른 문서 것으로 보고 이어 써서 새 generation에 남겼습니다. 그 generation은
    // 원본 전환(convert_saved)이 "원본이 소비하지 않는 chunk"로 거부했습니다.
    let locks = TempDir::new("open-paired-remove-locks");
    let (project, _) = text_project("open-paired-remove", &locks);
    let root = project.path();
    flip(&largest_chunk(root), None);
    let held = SaveLock::for_identity(locks.path(), &identity(root)).unwrap();
    let mut a = open(&project, &locks, 2);
    assert!(a.reconcile_pending(), "열기 맞춤 쓰기 실패");
    assert!(
        a.loaded_generation().is_some(),
        "짝인 current manifest가 base"
    );
    drop(held);
    a.apply(&rename(a.document().unwrap(), 5, 11, "저장됨"), 0)
        .unwrap();
    let remove = CommandTransaction::new(
        stellar_commands::id::CommandId::from_stable_id(StableId::new_v7(6, 0x0c0c, 6)),
        stellar_commands::id::CommandOrigin::User,
    )
    .with_command(
        a.document().unwrap().revision(),
        stellar_commands::command::Command::RemoveView(stellar_commands::page_view::RemoveView {
            view: sid(4),
        }),
    );
    a.apply(&remove, 0).unwrap();
    assert!(a.save_now().unwrap().written);
    drop(a);

    let removed = stellar_project::document_io::serialize::view_tree_chunk_id(sid(1), sid(4));
    let current = read_current_pointer(root).unwrap();
    let manifest = stellar_storage::generation::loader::read_manifest_file(root, &current).unwrap();
    assert!(
        manifest
            .chunk_pointers
            .iter()
            .all(|pointer| pointer.chunk_id != removed),
        "지운 View의 chunk가 남지 않음"
    );
    let lazy = LazyGeneration::open(root, project_id(), &mut NoopRecorder).unwrap();
    let model = load_document_from_generation(&lazy, sid(1), &mut NoopRecorder)
        .unwrap()
        .model;
    let text = read_source(root).unwrap().unwrap();
    stellar_project::document_io::session::convert_saved(root, &lazy, &model, Some(&text))
        .expect("새 generation을 원본으로 옮길 수 있음");
}
