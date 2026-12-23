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
use stellar_project::document_io::session::{read_source, read_source_dir, read_stamp};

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

/// `design/` 아래 원본 파일 bytes.
fn source_bytes(root: &Path) -> BTreeMap<String, String> {
    read_source_dir(&root.join("design")).unwrap()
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

fn flip(path: &Path, offset: Option<usize>) {
    let mut bytes = std::fs::read(path).unwrap();
    let at = offset.unwrap_or(bytes.len() / 2);
    bytes[at] ^= 0xff;
    std::fs::write(path, bytes).unwrap();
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
fn the_first_screen_of_an_empty_project_survives_undo_redo_save_and_reopen() {
    let locks = TempDir::new("first-screen-locks");
    let project = unsaved_project("first-screen");
    let mut a = open(&project, &locks, 1);
    assert!(a.document().is_none());
    let command = |n| CommandId::from_stable_id(StableId::new_v7(n, 0x0c0c, n));
    let ids = |n: u64| [n, n + 1, n + 2, n + 3, n + 4].map(sid);
    a.create_screen(command(900), "로그인".into(), ids(100))
        .unwrap();
    a.create_screen(command(901), "홈".into(), ids(200))
        .unwrap();
    assert_eq!(a.tabs().active_view(), Some(sid(200)));
    assert!(a.undo().unwrap());
    assert_eq!(a.tabs().active_view(), Some(sid(100)));
    assert!(a.undo().unwrap());
    assert_eq!(a.tabs().active_view(), None);
    assert!(a.redo().unwrap());
    assert!(a.redo().unwrap());
    assert_eq!(a.tabs().active_view(), Some(sid(200)));
    a.save_now().unwrap();

    let b = open(&project, &locks, 2);
    assert_eq!(json(&b), json(&a));
    assert_eq!(
        b.document().unwrap().model().definition().pages[0]
            .views
            .len(),
        2
    );
}
