//! 복구 체크포인트 수명 시험: 앱 데이터에만 기록(XIII.8.1), 자동 저장과 snapshot 공유(XIII.8.2), 복구 선택 뒤
//! 디스크 불변(XIII.8.4), 정상 종료 뒤 정리(XIII.8.7), 시작 probe와 두 선택(XIII.8.3).

use super::*;
use crate::app_window_tests::{open_project, open_window};
use crate::window_session::test_fixtures::{identity, rename, saved_project, sid, window, TempDir};

/// 프로젝트 폴더 전체(파일 경로 → bytes).
fn tree(root: &std::path::Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    fn walk(dir: &std::path::Path, out: &mut std::collections::BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, out);
            } else {
                out.insert(path.clone(), fs::read(&path).unwrap());
            }
        }
    }
    let mut out = std::collections::BTreeMap::new();
    walk(root, &mut out);
    out
}

/// 요청 없는 표시 변경 event(글꼴 적재 등)를 건너뛴 다음 완료 event.
fn next_event(app: &AppRuntime) -> RuntimeEvent {
    loop {
        let event = crate::app_window_tests::next_event(app);
        if event.request() != RequestId(0) {
            return event;
        }
    }
}

/// 복구본 저장소를 `store`로 바꾼 runtime.
fn app_with_store(store: &TempDir) -> AppRuntime {
    let mut app = AppRuntime::start().unwrap();
    app.recovery_root = Some(store.path().to_path_buf());
    app
}

/// 비정상 종료한 창 `owner`가 남긴 복구본을 쓰고 파일 수정 시각을 `written_at`으로 맞춥니다.
fn crashed_checkpoint(
    store: &RecoverySnapshotStore,
    id: &ProjectIdentity,
    owner: WindowSessionId,
    command: u64,
    name: &str,
    written_at: std::time::SystemTime,
) {
    let mut lost = ProjectWindowSession::load(id.clone(), owner).unwrap();
    lost.apply(&rename(lost.document().unwrap(), command, 11, name), 0)
        .unwrap();
    fs::create_dir_all(store.project_dir(id)).unwrap();
    Capture::from_window(&lost)
        .unwrap()
        .write(store, id, owner)
        .unwrap();
    fs::File::options()
        .write(true)
        .open(store.snapshot_path(id, owner))
        .unwrap()
        .set_modified(written_at)
        .unwrap();
}

/// 창 `a` 작업 문서의 node 11 이름과 dirty 여부.
fn frame_name(app: &AppRuntime, a: WindowSessionHandle) -> (String, bool) {
    app.sender
        .submit(move |ctx| {
            let session = &ctx.app_sessions().windows[&a].session;
            (
                session
                    .document()
                    .unwrap()
                    .model()
                    .record(sid(11))
                    .unwrap()
                    .display_name,
                session.has_unsaved_changes(),
            )
        })
        .unwrap()
        .wait()
        .unwrap()
}

#[test]
fn startup_probe_offers_the_newest_checkpoint_and_both_choices_apply() {
    // XIII.8.3: 앱 시작 뒤 창을 열면 최신 복구본 probe 결과를 돌려주고, 사용자는 폐기 또는 복구를 고릅니다.
    let project = saved_project("checkpoint-probe");
    let store_dir = TempDir::new("checkpoint-probe-store");
    let store = RecoverySnapshotStore::new(store_dir.path());
    let id = identity(project.path());
    let base = std::time::SystemTime::now() - Duration::from_secs(600);
    // 창 UUID 순서(창을 연 순서)와 마지막 기록 순서가 반대인 두 복구본.
    let newer = window(81);
    let older = window(82);
    crashed_checkpoint(&store, &id, older, 820, "먼저 남긴 편집", base);
    crashed_checkpoint(
        &store,
        &id,
        newer,
        810,
        "나중에 남긴 편집",
        base + Duration::from_secs(60),
    );

    let app = app_with_store(&store_dir);
    let owner = open_project(&app, project.path());
    let (a, _, _) = open_window(&app, owner);
    let probe = app.recovery_probe(a).unwrap().expect("최신 복구본 제안");
    assert_eq!(probe.candidate.window, newer, "마지막에 기록한 복구본");
    assert_eq!(probe.revision, 1);
    assert_eq!(probe.open_tabs, 1, "열린 기본 View 탭 하나");
    assert_eq!(probe.written_at, Some(base + Duration::from_secs(60)));
    let before = tree(project.path());

    // 선택 1: 폐기. 그 복구본만 지우고 다음 probe는 남은 복구본을 제안합니다. 창 문서는 그대로입니다.
    let request = app
        .recover_checkpoint(a, probe.candidate.clone(), RecoveryAction::Discard)
        .unwrap();
    assert!(matches!(
        next_event(&app),
        RuntimeEvent::WindowViewChanged { request: got, .. } if got == request
    ));
    assert_eq!(store.read_snapshot(&id, newer).unwrap(), None);
    assert!(!store.discarded_marker_path(&id, newer).exists());
    assert_ne!(frame_name(&app, a).0, "나중에 남긴 편집");
    let next = app.recovery_probe(a).unwrap().expect("남은 복구본");
    assert_eq!(next.candidate.window, older);
    // 이미 폐기한 후보를 다시 적용하면 거부합니다(같은 bytes 재확인).
    let request = app
        .recover_checkpoint(a, probe.candidate, RecoveryAction::Restore)
        .unwrap();
    assert!(matches!(
        next_event(&app),
        RuntimeEvent::RequestFailed { request: got, .. } if got == request
    ));

    // 선택 2: 복구. 새 in-memory 상태이고 디스크는 그대로입니다(XIII.8.4).
    let request = app
        .recover_checkpoint(a, next.candidate, RecoveryAction::Restore)
        .unwrap();
    assert!(matches!(
        next_event(&app),
        RuntimeEvent::WindowViewChanged { request: got, .. } if got == request
    ));
    assert_eq!(frame_name(&app, a), ("먼저 남긴 편집".to_string(), true));
    assert_eq!(
        tree(project.path()),
        before,
        "두 선택 모두 프로젝트 bytes 미변경"
    );
    app.shutdown().unwrap();
}

#[test]
fn restore_refuses_and_keeps_the_copy_when_a_saved_screen_file_changed() {
    // An outside edit leaves the cache generation alone. Restoring over it would later overwrite that edit.
    let project = saved_project("checkpoint-outside-edit");
    let store_dir = TempDir::new("checkpoint-outside-edit-store");
    let store = RecoverySnapshotStore::new(store_dir.path());
    let id = identity(project.path());
    let lost = window(83);
    crashed_checkpoint(
        &store,
        &id,
        lost,
        830,
        "잃은 편집",
        std::time::SystemTime::now(),
    );

    let app = app_with_store(&store_dir);
    let owner = open_project(&app, project.path());
    let (a, _, _) = open_window(&app, owner);
    let probe = app.recovery_probe(a).unwrap().expect("복구본 제안");
    let document = project.path().join("design/document.stellar.yaml");
    let mut text = fs::read_to_string(&document).unwrap();
    text.push_str("# outside edit\n");
    fs::write(&document, &text).unwrap();

    let request = app
        .recover_checkpoint(a, probe.candidate, RecoveryAction::Restore)
        .unwrap();
    assert!(matches!(
        next_event(&app),
        RuntimeEvent::RequestFailed { request: got, .. } if got == request
    ));
    assert_eq!(frame_name(&app, a), ("n11".to_string(), false));
    assert_eq!(fs::read_to_string(&document).unwrap(), text);
    assert!(store.read_snapshot(&id, lost).unwrap().is_some());
    app.shutdown().unwrap();
}
