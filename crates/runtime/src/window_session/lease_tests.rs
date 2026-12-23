//! 사용자 편집 경로의 에이전트 lease 판정 시험(XIX.4.3·XIX.4.5·XIX.4.7, ADR-0146).
//!
//! 창의 기록·Undo·Redo는 이 프로젝트의 모든 창·프로세스가 공유하는 조정자에서 lease를 읽어 판정합니다. 시험은 창과
//! 조정자가 같은 임시 잠금 디렉터리를 씁니다(제품 경로는 둘 다 OS 사용자 데이터의 잠금 디렉터리).

use super::test_fixtures::*;
use super::*;
use stellar_commands::lock::lease::{Lease, LeaseId, SubtreeLock, ViolationReason};

fn locks_of(locks: &TempDir) -> LockDir {
    let dir = locks.path().to_path_buf();
    LockDir::new(move || Ok(dir.clone()))
}

fn open(project: &TempDir, locks: &TempDir, n: u64) -> ProjectWindowSession {
    ProjectWindowSession::load_with_lock_dir(identity(project.path()), window(n), locks_of(locks))
        .unwrap()
}

fn coordinator(
    project: &TempDir,
    locks: &TempDir,
) -> stellar_commands::lock::coordinator::ProjectLockCoordinator {
    stellar_ops::lock::lease_coordinator(locks.path(), project_id(), project.path()).unwrap()
}

fn lease_on(session: &ProjectWindowSession, id: u64, root: u64) -> Lease {
    Lease {
        id: LeaseId(sid(id)),
        subtrees: vec![
            SubtreeLock::capture(session.document().unwrap().model(), sid(root)).unwrap(),
        ],
        externals: Vec::new(),
    }
}

fn name_of(session: &ProjectWindowSession, node: u64) -> String {
    session
        .document()
        .unwrap()
        .model()
        .record(sid(node))
        .unwrap()
        .display_name
}

fn leased(error: WindowSessionEditError) -> ViolationReason {
    match error {
        WindowSessionEditError::History(HistoryError::Lease(
            stellar_commands::lock::lease::LeasedExecutionError::Lease(violation),
        )) => violation.reason,
        other => panic!("lease 거부가 아님: {other:?}"),
    }
}

#[test]
fn every_window_of_the_project_rejects_user_edits_inside_another_processs_lease() {
    // 검증 기준(XIX.4.3 operation matrix의 창 경로, XIX.4.5 multi-window): 조정자에 잡힌 lease(다른 프로세스와 같은
    // 경로)는 같은 프로젝트의 두 창 모두에서 그 subtree의 사용자 편집·Undo를 막습니다. lease 밖 편집은 됩니다.
    let project = saved_project("lease-windows");
    let locks = TempDir::new("lease-windows-locks");
    let mut first = open(&project, &locks, 1);
    let mut second = open(&project, &locks, 2);
    // lease 전에 첫 창이 11을 한 번 바꿉니다(Undo 대상).
    let tx = rename(first.document().unwrap(), 1, 11, "전");
    first.apply(&tx, history_label::NONE).unwrap();
    let held = coordinator(&project, &locks)
        .try_acquire(lease_on(&first, 900, 11))
        .unwrap();

    for (session, command) in [(&mut first, 2), (&mut second, 3)] {
        let revision = session.revision();
        let tx = rename(session.document().unwrap(), command, 11, "후");
        let error = session.apply(&tx, history_label::NONE).unwrap_err();
        assert_eq!(leased(error), ViolationReason::Leased(LeaseId(sid(900))));
        assert_eq!(
            session.revision(),
            revision,
            "거부된 편집은 revision을 올리지 않습니다"
        );
        assert_ne!(name_of(session, 11), "후");
        // lease 밖(12)은 됩니다.
        let tx = rename(session.document().unwrap(), command + 10, 12, "밖");
        session.apply(&tx, history_label::NONE).unwrap();
    }
    // 첫 창: 12 Undo는 되고, 그다음 11 Undo(lease 전 사용자 편집)는 lease 안이라 거부되며 항목이 남습니다.
    assert!(first.undo().unwrap());
    let error = first.undo().unwrap_err();
    assert!(matches!(leased(error), ViolationReason::Leased(_)));
    assert_eq!(name_of(&first, 11), "전");

    // lease를 풀면 두 창 모두 같은 편집이 됩니다.
    held.release().unwrap();
    assert!(first.undo().unwrap());
    assert_eq!(name_of(&first, 11), "n11");
    let tx = rename(second.document().unwrap(), 4, 11, "풀린 뒤");
    second.apply(&tx, history_label::NONE).unwrap();
}
