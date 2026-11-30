//! 사용자 편집 경로의 에이전트 lease 판정 시험(XIX.4.3·XIX.4.5·XIX.4.7, ADR-0146).
//!
//! 창의 기록·Undo·Redo는 이 프로젝트의 모든 창·프로세스가 공유하는 조정자에서 lease를 읽어 판정합니다. 시험은 창과
//! 조정자가 같은 임시 잠금 디렉터리를 씁니다(제품 경로는 둘 다 OS 사용자 데이터의 잠금 디렉터리).

use super::test_fixtures::*;
use super::*;
use stellar_agent_edit::agent_history::SessionOrigin;
use stellar_agent_edit::lease::{LeaseState, LeaseTargets};
use stellar_agent_edit::permission::AgentSessionId;
use stellar_agent_edit::provenance::UserUiAction;
use stellar_commands::lock::lease::{Conflict, Lease, LeaseId, SubtreeLock, ViolationReason};
use stellar_ops::apply::{apply, ApplyError, ApplyMode, ApplyRequest, CommandInput};
use stellar_ops::lock::LockPolicy;
use stellar_ops::snapshot::open_snapshot;

use crate::agent_edit::{AgentWindow, WindowAgentEdit};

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

#[test]
fn stellar_apply_and_the_app_window_see_the_same_lease() {
    // 검증 기준(XIX.4.5 process): 앱 창이 잡은 lease(에이전트 승인)를 `stellar apply`(ops::apply)가 같은 조정자에서
    // 읽어 같은 판정으로 거부합니다.
    let project = saved_project("lease-cli");
    let locks = TempDir::new("lease-cli-locks");
    let mut session = open(&project, &locks, 1);
    let mut agent = WindowAgentEdit::default();
    let mut window = AgentWindow::new(&mut session, &mut agent);
    let agent_session = AgentSessionId(sid(700));
    window
        .start_session(agent_session, SessionOrigin::ExternalClient, "외부", 10)
        .unwrap();
    let targets = LeaseTargets {
        document: sid(1),
        targets: vec![sid(11)],
        externals: Vec::new(),
    };
    window
        .submit_lease(agent_session, LeaseId(sid(900)), &targets)
        .unwrap();
    assert_eq!(
        window
            .approve_lease(LeaseId(sid(900)), UserUiAction::from_user_interface())
            .unwrap(),
        LeaseState::Granted
    );
    // 같은 창의 사용자 편집도 거부됩니다(에이전트가 쥔 lease를 창이 조정자에서 읽음).
    let tx = rename(window.session().document().unwrap(), 5, 11, "사용자");
    let error = session_apply(&mut window, &tx);
    assert!(matches!(leased(error), ViolationReason::Leased(_)));

    let snapshot = open_snapshot(project.path()).unwrap();
    let request = ApplyRequest {
        base_revision: snapshot.revision(),
        document: sid(1),
        commands: vec![CommandInput::SetVisible {
            node: sid(11),
            visible: false,
        }],
    };
    let policy = LockPolicy::Required {
        dir: locks.path().to_path_buf(),
    };
    match apply(project.path(), &request, ApplyMode::Write, &policy) {
        Err(ApplyError::Rejected { reason, .. }) => assert!(reason.contains("lease"), "{reason}"),
        other => panic!("lease 거부가 아님: {other:?}"),
    }
}

fn session_apply(
    window: &mut AgentWindow<'_>,
    tx: &stellar_commands::transaction::CommandTransaction,
) -> WindowSessionEditError {
    window.session.apply(tx, history_label::NONE).unwrap_err()
}

#[test]
fn a_lease_request_waits_for_the_users_gesture_and_is_granted_after_it_ends() {
    // 검증 기준(XIX.4.7): drag 중인 node에 대한 lease 승인은 기다리고, gesture가 끝나면 다시 시도해 획득합니다. lease
    // 안 node에서는 gesture를 시작할 수 없습니다.
    let project = saved_project("lease-gesture");
    let locks = TempDir::new("lease-gesture-locks");
    let mut session = open(&project, &locks, 1);
    let mut agent = WindowAgentEdit::default();
    let mut window = AgentWindow::new(&mut session, &mut agent);
    window.begin_gesture(sid(800), &[sid(11)]).unwrap();
    let agent_session = AgentSessionId(sid(700));
    window
        .start_session(agent_session, SessionOrigin::ExternalClient, "외부", 10)
        .unwrap();
    let targets = LeaseTargets {
        document: sid(1),
        targets: vec![sid(11)],
        externals: Vec::new(),
    };
    window
        .submit_lease(agent_session, LeaseId(sid(900)), &targets)
        .unwrap();
    let state = window
        .approve_lease(LeaseId(sid(900)), UserUiAction::from_user_interface())
        .unwrap();
    assert!(
        matches!(
            state,
            LeaseState::WaitingForGesture(Conflict::Gesture { .. })
        ),
        "{state:?}"
    );
    assert!(
        window.agent().lease_table().unwrap().is_empty(),
        "drag 중에는 잠그지 않습니다"
    );
    let retried = window.end_gesture();
    assert_eq!(retried.len(), 1);
    assert_eq!(retried[0].1, Ok(LeaseState::Granted));
    // 이제 lease 안(11)에서는 gesture를 시작할 수 없습니다.
    match window.begin_gesture(sid(801), &[sid(11)]) {
        Err(WindowSessionEditError::GestureBlocked(Conflict::Subtree { .. })) => {}
        other => panic!("gesture 거부가 아님: {other:?}"),
    }
    assert!(!window.session().gesture_active());
}

#[test]
fn user_edits_read_leases_without_creating_the_coordination_directory() {
    // ADR-0146 개정(2026-11-30): 판정용 읽기는 조정 디렉터리가 없으면 만들지 않고 빈 목록으로 판정합니다(`stellar apply`와
    // 같은 규칙). 조작 표시는 다른 창·프로세스의 lease 요청이 봐야 하므로 만듭니다. 디렉터리가 있는데 읽을 수 없으면
    // 편집을 거부합니다(fail closed).
    let project = saved_project("lease-no-create");
    let locks = TempDir::new("lease-no-create-locks");
    let mut session = open(&project, &locks, 1);
    let leases_dir = locks
        .path()
        .join(stellar_commands::lock::coordinator::LEASE_DIR);
    let tx = rename(session.document().unwrap(), 1, 12, "편집");
    session.apply(&tx, history_label::NONE).unwrap();
    assert!(session.undo().unwrap());
    assert!(session.redo().unwrap());
    assert!(
        !leases_dir.exists(),
        "사용자 편집·Undo·Redo는 조정 디렉터리를 만들지 않음"
    );

    session.begin_gesture(sid(800), &[sid(12)]).unwrap();
    assert!(leases_dir.exists(), "조작 표시는 조정 디렉터리를 만듦");
    assert!(session.end_gesture());

    // 조정 디렉터리에 읽을 수 없는 항목(디렉터리)이 있으면 판정할 수 없으므로 거부합니다.
    let coordinator = coordinator(&project, &locks);
    std::fs::create_dir_all(coordinator.dir().join("lease-broken.txt")).unwrap();
    let revision = session.revision();
    let tx = rename(session.document().unwrap(), 2, 12, "거부");
    match session.apply(&tx, history_label::NONE) {
        Err(WindowSessionEditError::Leases(_)) => {}
        other => panic!("조정자 읽기 실패 거부가 아님: {other:?}"),
    }
    assert_eq!(session.revision(), revision);
    assert_eq!(name_of(&session, 12), "편집");
}

#[test]
fn use_current_window_does_not_write_over_a_leased_agent_change_saved_by_another_window() {
    // ADR-0146 개정(2026-11-30): 다른 창의 자동 저장에 lease 안 에이전트 batch가 들어 있으면, 이 창의 두 선택지 "이 창
    // 버전으로 저장"이 그 node를 옛 값으로 되쓰지 않고 이유와 함께 거부합니다. lease가 끝나면 같은 선택이 그대로 씁니다.
    use stellar_agent_edit::attached::edit::agent_transaction;
    use stellar_commands::command::Command;
    use stellar_storage::generation::current::read_current_pointer;

    let project = saved_project("lease-use-current");
    let locks = TempDir::new("lease-use-current-locks");
    let mut a = open(&project, &locks, 1);
    let mut b = open(&project, &locks, 2);
    let tx = rename(b.document().unwrap(), 2, 12, "B 편집");
    b.apply(&tx, history_label::NONE).unwrap();

    let mut agent = WindowAgentEdit::default();
    let agent_session = AgentSessionId(sid(700));
    let lease = LeaseId(sid(900));
    {
        let mut window = AgentWindow::new(&mut a, &mut agent);
        window
            .start_session(agent_session, SessionOrigin::ExternalClient, "외부", 10)
            .unwrap();
        let targets = LeaseTargets {
            document: sid(1),
            targets: vec![sid(11)],
            externals: Vec::new(),
        };
        window.submit_lease(agent_session, lease, &targets).unwrap();
        assert_eq!(
            window
                .approve_lease(lease, UserUiAction::from_user_interface())
                .unwrap(),
            LeaseState::Granted
        );
        let tx = agent_transaction(
            window.session().revision(),
            lease,
            CommandId::from_stable_id(StableId::new_v7(1, 0x0d0d, 1)),
            vec![Command::rename_node(sid(11), "에이전트".to_string())],
        );
        let proposal = window.queue_proposal(agent_session, tx).unwrap();
        window
            .apply_proposal(agent_session, proposal, UserUiAction::from_user_interface())
            .unwrap();
    }
    // 창 A의 자동 저장과 같은 쓰기: 에이전트 batch가 디스크에 들어갑니다.
    assert!(a.save_now().unwrap().written);
    assert_eq!(
        b.stale_state().unwrap(),
        Some((WriterProvenance::AppWindow, StaleResolution::Choose))
    );
    let before = read_current_pointer(project.path()).unwrap();
    match b.resolve_stale(StaleSaveChoice::UseCurrentWindow) {
        Err(StaleResolveError::Leased(violation)) => {
            assert_eq!(violation.node, sid(11));
            assert_eq!(violation.reason, ViolationReason::Leased(lease));
        }
        other => panic!("lease 거부가 아님: {other:?}"),
    }
    assert_eq!(
        read_current_pointer(project.path()).unwrap(),
        before,
        "아무것도 쓰지 않음"
    );
    assert!(b.has_unsaved_changes(), "B 편집은 메모리에 남음");
    assert_eq!(name_of(&b, 12), "B 편집");

    // 에이전트가 끝내 lease가 풀리면 같은 선택이 이 창 버전을 씁니다(두 선택지 의미 그대로).
    AgentWindow::new(&mut a, &mut agent)
        .complete(
            agent_session,
            CommandId::from_stable_id(StableId::new_v7(2, 0x0d0d, 2)),
        )
        .unwrap();
    assert!(matches!(
        b.resolve_stale(StaleSaveChoice::UseCurrentWindow),
        Ok(StaleResolved::Saved(_))
    ));
    assert!(!b.has_unsaved_changes());
}
