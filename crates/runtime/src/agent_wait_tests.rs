//! 승인 대기 결과 test (XIX.9.5, ADR-0139 결정 5).

use std::time::{Duration, Instant};

use stellar_agent_edit::agent_history::EndReason;
use stellar_agent_edit::permission::Permission;
use stellar_commands::codec::encode_command;
use stellar_commands::command::Command;
use stellar_commands::id::CommandId;
use stellar_core_types::ids::StableId;
use stellar_local_ipc::frame::Frame;

use super::*;
use crate::agent_attached::{AgentConnection, AppAgentHost};
use crate::agent_edit::{project_revision, WindowAgentEdit};
use crate::agent_frame::AgentFrontEnd;
use crate::agent_io::AgentReply;
use crate::app::{AppRuntime, WindowSessionHandle};
use crate::app_window_tests::{open_project, open_window};
use crate::window_session::test_fixtures::{locks_at, saved_project, sid, TempDir};
use stellar_agent_protocol::host::HostRefusal;
use stellar_agent_protocol::outcome::ResultKind;

const WAIT: Duration = Duration::from_secs(5);

fn ui() -> UserUiAction {
    UserUiAction::from_user_interface()
}

struct App {
    _project: TempDir,
    _locks: TempDir,
    app: std::sync::Arc<AppRuntime>,
    window: WindowSessionHandle,
}

fn app(tag: &str) -> App {
    let project = saved_project(tag);
    let locks = TempDir::new(&format!("{tag}-locks"));
    let app = AppRuntime::start().unwrap();
    let owner = open_project(&app, project.path());
    let (window, _, _) = open_window(&app, owner);
    let dir = locks.path().to_path_buf();
    app.with_agent_edit(window, move |w| {
        w.session.set_lock_dir(locks_at(&dir));
    })
    .unwrap()
    .wait_timeout(WAIT)
    .unwrap()
    .unwrap()
    .unwrap();
    App {
        _project: project,
        _locks: locks,
        app: std::sync::Arc::new(app),
        window,
    }
}

fn on<T: Send + 'static>(
    app: &AppRuntime,
    window: WindowSessionHandle,
    job: impl FnOnce(&mut AgentWindow<'_>) -> T + Send + 'static,
) -> T {
    app.with_agent_edit(window, job)
        .unwrap()
        .wait_timeout(WAIT)
        .unwrap()
        .unwrap()
        .unwrap()
}

/// 외부 연결 하나를 창에 묶고 첫 연결을 승인합니다.
fn connected(f: &App, wait: Duration) -> (AgentFrontEnd, AgentConnection, AgentSessionId) {
    let mut front =
        AgentFrontEnd::new(AppAgentHost::new(f.app.agent_io())).with_approval_wait(wait);
    let conn = AgentConnection(9);
    let (session, mut started) = front.connect_external(conn, f.window, "외부").unwrap();
    started
        .wait_timeout(WAIT)
        .unwrap()
        .unwrap()
        .unwrap()
        .unwrap();
    on(&f.app, f.window, move |w| {
        let key = w.permission_key(session);
        w.agent
            .permissions_mut(ui())
            .respond_connection(&key, true)
            .unwrap();
    });
    (front, conn, session)
}

fn begin(request: u64) -> Frame {
    Frame::BeginEdit {
        request,
        document: sid(1),
        targets: vec![sid(11)],
        externals: Vec::new(),
        description: "이름 정리".to_string(),
    }
}

fn rename(request: u64, base: String, name: &str) -> Frame {
    let command = Command::rename_node(sid(11), name.to_string());
    Frame::Propose {
        request,
        base_revision: base,
        document: sid(1),
        commands: vec![(command.kind().name().to_string(), encode_command(&command))],
    }
}

/// 사용자 UI 동작 하나를 다른 스레드에서 합니다: `ready`가 참이 될 때까지 기다렸다가 `act`를 실행합니다.
fn user_later<R: Send + 'static>(
    f: &App,
    session: AgentSessionId,
    act: impl Fn(&mut AgentWindow<'_>, AgentSessionId) -> Option<R> + Send + Sync + 'static,
) -> std::thread::JoinHandle<R> {
    let app = std::sync::Arc::clone(&f.app);
    let window = f.window;
    let act = std::sync::Arc::new(act);
    std::thread::spawn(move || {
        let deadline = Instant::now() + WAIT;
        loop {
            let act = std::sync::Arc::clone(&act);
            if let Some(result) = on(&app, window, move |w| act(w, session)) {
                return result;
            }
            assert!(Instant::now() < deadline, "사용자 동작 대상이 생기지 않음");
            std::thread::sleep(Duration::from_millis(5));
        }
    })
}

fn approve_when_requested(f: &App, session: AgentSessionId) -> std::thread::JoinHandle<()> {
    user_later(f, session, |w, session| {
        let lease = w.agent().sessions().lease(session)?;
        w.approve_lease(lease, ui()).unwrap();
        Some(())
    })
}

fn granted(f: &App, front: &mut AgentFrontEnd, conn: AgentConnection, session: AgentSessionId) {
    let approver = approve_when_requested(f, session);
    assert_eq!(
        front.handle(conn, begin(1), WAIT),
        Ok(AgentReply::LeaseRequested(LeaseState::Granted))
    );
    approver.join().unwrap();
}

fn pending_requests(f: &App, session: AgentSessionId) -> (usize, bool, usize) {
    on(&f.app, f.window, move |w| {
        let key = w.permission_key(session);
        let confirmations = Permission::ALL
            .into_iter()
            .filter(|p| {
                matches!(
                    w.agent().permissions().confirmation(&key, *p),
                    stellar_agent_edit::permission::Confirmation::Pending(_)
                )
            })
            .count();
        (
            w.agent().sessions().pending_proposals(session),
            w.agent().lease_table().unwrap().is_empty(),
            confirmations,
        )
    })
}

#[test]
fn begin_and_propose_wait_for_the_user_decision() {
    // 결과 종류: 승인은 ok(`lease-granted`, `applied`), 거부는 판정 표의 거부입니다.
    let f = app("agent-wait-decision");
    let (mut front, conn, session) = connected(&f, WAIT);
    granted(&f, &mut front, conn, session);
    let base = on(&f.app, f.window, |w| {
        project_revision(w.session()).to_string()
    });
    // 사용자가 제안을 승인해 적용하면 `applied`입니다.
    let app = std::sync::Arc::clone(&f.app);
    let window = f.window;
    let applier = std::thread::spawn(move || {
        let deadline = Instant::now() + WAIT;
        loop {
            let proposal = on(&app, window, move |w| {
                (w.agent().sessions().pending_proposals(session) > 0)
                    .then(|| {
                        (1..10)
                            .map(ProposalId)
                            .find(|p| w.agent().sessions().proposal(session, *p).is_some())
                    })
                    .flatten()
            });
            if let Some(proposal) = proposal {
                let applied = app
                    .apply_agent_proposal(
                        window,
                        session,
                        proposal,
                        UserUiAction::from_user_interface(),
                    )
                    .unwrap()
                    .recv_timeout(WAIT)
                    .unwrap();
                assert_eq!(applied.error, None);
                return;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let applied = front.handle(conn, rename(2, base.clone(), "에이전트"), WAIT);
    assert!(matches!(applied, Ok(AgentReply::Applied(_))), "{applied:?}");
    applier.join().unwrap();
    // 사용자가 제안을 거부하면 `proposal-rejected`입니다.
    let rejecter = user_later(&f, session, |w, session| {
        let proposal = (1..10)
            .map(ProposalId)
            .find(|p| w.agent().sessions().proposal(session, *p).is_some())?;
        w.reject_proposal(session, proposal, ui()).unwrap();
        Some(())
    });
    let base = on(&f.app, f.window, |w| {
        project_revision(w.session()).to_string()
    });
    assert_eq!(
        front.handle(conn, rename(3, base, "거부"), WAIT),
        Err(HostRefusal::new(ResultKind::Rejected, "proposal-rejected"))
    );
    rejecter.join().unwrap();
    assert_eq!(
        front
            .handle(conn, Frame::Complete { request: 4 }, WAIT)
            .map(|_| ()),
        Ok(())
    );
    // 사용자가 lease를 거부하면 `lease-denied`이고 세션은 다음 요청을 받습니다.
    let denier = user_later(&f, session, |w, session| {
        let lease = w.agent().sessions().lease(session)?;
        w.deny_lease(lease, ui()).unwrap();
        Some(())
    });
    assert_eq!(
        front.handle(conn, begin(5), WAIT),
        Err(HostRefusal::new(ResultKind::Rejected, "lease-denied"))
    );
    denier.join().unwrap();
    assert_eq!(front.lease(conn), None);
    assert_eq!(pending_requests(&f, session), (0, true, 0));
}

#[test]
fn unanswered_requests_are_closed_as_rejected_at_the_wait_limit() {
    // 검증 기준(XIX.9.5): 대기 상한 초과 fixture에서 거부. 사용자가 응답하지 않으면 lease 요청·제안을 거부로 닫고
    // `approval-expired`입니다. 닫은 뒤 대기 요청은 0이고 세션은 다음 요청을 받습니다.
    let f = app("agent-wait-expire");
    let limit = Duration::from_millis(200);
    let (mut front, conn, session) = connected(&f, limit);
    let started = Instant::now();
    assert_eq!(
        front.handle(conn, begin(1), WAIT),
        Err(HostRefusal::new(ResultKind::Rejected, "approval-expired"))
    );
    assert!(started.elapsed() >= limit, "상한까지 기다림");
    assert!(started.elapsed() < WAIT, "상한 뒤 곧 답함");
    assert_eq!(front.lease(conn), None);
    assert!(on(&f.app, f.window, move |w| w
        .agent()
        .sessions()
        .lease(session)
        .is_none()));
    assert_eq!(pending_requests(&f, session), (0, true, 0));
    // 제안도 상한에서 닫힙니다.
    granted(&f, &mut front, conn, session);
    let base = on(&f.app, f.window, |w| {
        project_revision(w.session()).to_string()
    });
    assert_eq!(
        front.handle(conn, rename(2, base, "응답 없음"), WAIT),
        Err(HostRefusal::new(ResultKind::Rejected, "approval-expired"))
    );
    assert_eq!(pending_requests(&f, session).0, 0, "닫은 제안 0");
    let name = on(&f.app, f.window, |w| {
        w.session()
            .document()
            .unwrap()
            .model()
            .record(sid(11))
            .unwrap()
            .display_name
    });
    assert_eq!(name, "n11", "닫은 제안은 적용하지 않음");
}

#[test]
fn session_end_while_waiting_closes_everything_as_rejected() {
    // 검증 기준(XIX.9.5): 세션 종료 후 대기 요청 0. 기다리는 동안 사용자가 세션을 중지하면 `session-ended`이고 lease 요청·
    // 제안·확인 요청이 모두 닫혀 있습니다.
    let f = app("agent-wait-ended");
    let (mut front, conn, session) = connected(&f, WAIT);
    let stopper = user_later(&f, session, |w, session| {
        w.agent().sessions().lease(session)?;
        let entry = CommandId::from_stable_id(StableId::new_v7(77, 7, 77));
        w.end(session, EndReason::UserStopped, entry, 1).unwrap();
        Some(())
    });
    assert_eq!(
        front.handle(conn, begin(1), WAIT),
        Err(HostRefusal::new(ResultKind::Rejected, "session-ended"))
    );
    stopper.join().unwrap();
    assert_eq!(pending_requests(&f, session), (0, true, 0));
    assert!(!on(&f.app, f.window, move |w| w
        .agent()
        .sessions()
        .is_active(session)));
}

#[test]
fn status_round_trip_is_far_below_the_wait_margin() {
    // 대기 상한 근거 실측: 상태 조회 job 왕복(앞단 → I/O 접수 → document thread → 응답)이 bridge 상한과 앱 대기 상한의 여유
    // 5 s보다 훨씬 짧습니다. 값은 보고서에 적습니다.
    let f = app("agent-wait-measure");
    let (front, conn, session) = connected(&f, WAIT);
    let io = f.app.agent_io();
    let rounds = 200u32;
    let started = Instant::now();
    for _ in 0..rounds {
        let ticket = io
            .submit(
                f.window,
                crate::agent_io::AgentRequest::Status {
                    session,
                    target: PendingTarget::Lease(stellar_commands::lock::lease::LeaseId(sid(1))),
                },
            )
            .unwrap();
        let mut ticket = ticket;
        ticket
            .wait_timeout(WAIT)
            .unwrap()
            .unwrap()
            .unwrap()
            .unwrap();
    }
    let per = started.elapsed() / rounds;
    eprintln!("상태 조회 왕복 평균: {per:?}");
    assert!(per < Duration::from_millis(100), "{per:?}");
    let _ = (front, conn);
}

#[test]
fn gesture_retry_conflict_closes_the_request_as_lease_conflict() {
    // gesture 때문에 기다리던 lease 요청을 gesture 뒤 다시 시도했을 때 다른 lease와 겹치면, 사용자 승인 때 겹친 경우와
    // 같이 세션에서 떼고 판정 `lease-conflict`를 남깁니다(XIX.4.6, XIX.4.7, XIX.9.5).
    use crate::window_session::test_fixtures::open_with_locks;
    use stellar_agent_edit::agent_history::SessionOrigin;
    use stellar_agent_edit::lease::{LeaseServiceError, LeaseTargets};
    use stellar_commands::lock::coordinator::Gesture;
    use stellar_commands::lock::lease::{LeaseId, SubtreeLock};

    let project = saved_project("agent-wait-retry-conflict");
    let locks = TempDir::new("agent-wait-retry-conflict-locks");
    let mut session = open_with_locks(&project, &locks, 1);
    let mut agent = WindowAgentEdit::default();
    let mut w = AgentWindow::new(&mut session, &mut agent);
    let targets = LeaseTargets {
        document: sid(1),
        targets: vec![sid(11)],
        externals: Vec::new(),
    };
    let start = |w: &mut AgentWindow<'_>, n: u64| {
        let id = AgentSessionId(sid(n));
        w.start_session(id, SessionOrigin::ExternalClient, "외부", 1)
            .unwrap();
        let key = w.permission_key(id);
        w.agent
            .permissions_mut(ui())
            .respond_connection(&key, true)
            .unwrap();
        id
    };
    let first = start(&mut w, 730);
    let waiting = LeaseId(sid(931));
    w.submit_lease(first, waiting, &targets).unwrap();
    let node = SubtreeLock::capture(w.session().document().unwrap().model(), sid(11)).unwrap();
    let drag = w
        .agent()
        .leases
        .as_ref()
        .unwrap()
        .coordinator()
        .begin_gesture(Gesture {
            id: sid(732),
            nodes: vec![node],
        })
        .unwrap();
    assert!(matches!(
        w.approve_lease(waiting, ui()),
        Ok(LeaseState::WaitingForGesture(_))
    ));
    assert_eq!(
        w.pending_status(first, PendingTarget::Lease(waiting)),
        PendingStatus::Waiting
    );
    drag.end().unwrap();
    // gesture가 끝난 사이 다른 세션이 같은 node를 잠급니다.
    let second = start(&mut w, 731);
    let held = LeaseId(sid(932));
    w.submit_lease(second, held, &targets).unwrap();
    assert_eq!(w.approve_lease(held, ui()).unwrap(), LeaseState::Granted);

    let retried = w.retry_waiting_leases();
    assert!(
        matches!(
            retried.as_slice(),
            [(id, Err(LeaseServiceError::Conflict(_)))] if *id == waiting
        ),
        "{retried:?}"
    );
    assert_eq!(
        w.pending_status(first, PendingTarget::Lease(waiting)),
        PendingStatus::Decided(Verdict::LeaseConflict)
    );
    assert_eq!(w.agent().sessions().lease(first), None, "세션에서 뗀 요청");
    assert_eq!(w.agent().sessions().lease(second), Some(held));
}

#[test]
fn approved_proposal_still_applying_at_the_limit_answers_applied() {
    // 대기 상한에 닿았을 때 사용자가 이미 승인해 나눠 적용하는 중인 제안은 닫지 않습니다. 그 사이 남은 batch가 적용되면
    // 거부(`approval-expired`)가 아니라 `applied`로 답합니다(실제 문서 상태와 같은 판정).
    let f = app("agent-wait-applying");
    let limit = Duration::from_millis(300);
    let (mut front, conn, session) = connected(&f, limit);
    granted(&f, &mut front, conn, session);
    let base = on(&f.app, f.window, |w| {
        project_revision(w.session()).to_string()
    });
    // 첫 batch(command 1개)만 적용하고, 상한이 지난 뒤 나머지를 적용합니다.
    let first = user_later(&f, session, |w, session| {
        let proposal = (1..10)
            .map(ProposalId)
            .find(|p| w.agent().sessions().proposal(session, *p).is_some())?;
        let chunk = w.apply_proposal_chunk(session, proposal, 1, ui()).unwrap();
        assert_eq!(chunk.remaining, 1);
        Some(proposal)
    });
    let app = std::sync::Arc::clone(&f.app);
    let window = f.window;
    let rest = std::thread::spawn(move || {
        let proposal = first.join().unwrap();
        std::thread::sleep(limit + Duration::from_millis(200));
        on(&app, window, move |w| {
            w.apply_proposal_chunk(session, proposal, usize::MAX, ui())
                .unwrap()
                .remaining
        })
    });
    let commands = [
        Command::rename_node(sid(11), "첫 batch".to_string()),
        Command::rename_node(sid(11), "둘째 batch".to_string()),
    ];
    let frame = Frame::Propose {
        request: 2,
        base_revision: base,
        document: sid(1),
        commands: commands
            .iter()
            .map(|c| (c.kind().name().to_string(), encode_command(c)))
            .collect(),
    };
    let answered = front.handle(conn, frame, WAIT);
    assert_eq!(rest.join().unwrap(), 0);
    assert!(
        matches!(answered, Ok(AgentReply::Applied(_))),
        "{answered:?}"
    );
    let name = on(&f.app, f.window, |w| {
        w.session()
            .document()
            .unwrap()
            .model()
            .record(sid(11))
            .unwrap()
            .display_name
    });
    assert_eq!(name, "둘째 batch");
}

#[test]
fn a_gesture_replaced_by_the_next_one_does_not_expire_the_waiting_request() {
    // ADR-0146 개정(2026-11-30): 다음 조작 표시(`begin_gesture`)가 진행 중 표시를 조용히 끝내도, 기다리던 lease 요청은 상한
    // 닫기 전에 조정자를 다시 봐 획득합니다(`approval-expired`로 닫지 않음).
    use crate::window_session::test_fixtures::open_with_locks;
    use stellar_agent_edit::agent_history::SessionOrigin;
    use stellar_agent_edit::lease::LeaseTargets;
    use stellar_commands::lock::lease::LeaseId;

    let project = saved_project("agent-wait-gesture-replaced");
    let locks = TempDir::new("agent-wait-gesture-replaced-locks");
    let mut session = open_with_locks(&project, &locks, 1);
    let mut agent = WindowAgentEdit::default();
    let mut w = AgentWindow::new(&mut session, &mut agent);
    w.begin_gesture(sid(800), &[sid(11)]).unwrap();
    let id = AgentSessionId(sid(740));
    w.start_session(id, SessionOrigin::ExternalClient, "외부", 1)
        .unwrap();
    let lease = LeaseId(sid(941));
    let targets = LeaseTargets {
        document: sid(1),
        targets: vec![sid(11)],
        externals: Vec::new(),
    };
    w.submit_lease(id, lease, &targets).unwrap();
    assert!(matches!(
        w.approve_lease(lease, ui()),
        Ok(LeaseState::WaitingForGesture(_))
    ));
    // 다른 node의 다음 조작이 앞 표시를 끝냅니다(그 자리에서 다시 시도하지 않음).
    w.begin_gesture(sid(801), &[sid(12)]).unwrap();
    assert_eq!(
        w.expire_pending(id, PendingTarget::Lease(lease)),
        PendingStatus::Decided(Verdict::LeaseGranted)
    );
    assert_eq!(w.agent().sessions().lease(id), Some(lease));
}

#[test]
fn a_gesture_ending_in_another_window_grants_the_waiting_request_before_the_limit() {
    // ADR-0146 개정(2026-11-30): gesture는 프로젝트 조정자에 걸리므로 다른 창의 조작도 이 창의 lease 승인을 기다리게 합니다.
    // 그 조작이 다른 창에서 끝나면 기다리던 요청은 승인 대기 상태 조회에서 다시 시도해 상한 전에 `lease-granted`입니다.
    let project = saved_project("agent-wait-other-window");
    let locks = TempDir::new("agent-wait-other-window-locks");
    let app = AppRuntime::start().unwrap();
    let owner = open_project(&app, project.path());
    let (a, _, _) = open_window(&app, owner);
    let (b, _, _) = open_window(&app, owner);
    for window in [a, b] {
        let dir = locks.path().to_path_buf();
        on(&app, window, move |w| {
            w.session.set_lock_dir(locks_at(&dir))
        });
    }
    let f = App {
        _project: project,
        _locks: locks,
        app: std::sync::Arc::new(app),
        window: a,
    };
    let limit = Duration::from_secs(4);
    let (mut front, conn, session) = connected(&f, limit);
    let app = std::sync::Arc::clone(&f.app);
    let user = std::thread::spawn(move || {
        let deadline = Instant::now() + WAIT;
        while on(&app, a, move |w| w.agent().sessions().lease(session)).is_none() {
            assert!(Instant::now() < deadline, "lease 요청이 오지 않음");
            std::thread::sleep(Duration::from_millis(5));
        }
        // 창 B에서 node 11 조작을 시작한 채 창 A에서 승인하면 기다립니다.
        on(&app, b, |w| w.begin_gesture(sid(800), &[sid(11)]).unwrap());
        let state = on(&app, a, move |w| {
            let lease = w.agent().sessions().lease(session).unwrap();
            w.approve_lease(lease, ui()).unwrap()
        });
        assert!(
            matches!(state, LeaseState::WaitingForGesture(_)),
            "{state:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
        // 창 B의 조작 끝은 창 B의 에이전트만 다시 시도합니다(기다리던 요청은 창 A에 있음).
        on(&app, b, |w| w.end_gesture().len())
    });
    let started = Instant::now();
    assert_eq!(
        front.handle(conn, begin(1), WAIT),
        Ok(AgentReply::LeaseRequested(LeaseState::Granted))
    );
    assert!(started.elapsed() < limit, "상한 전에 승인");
    assert_eq!(user.join().unwrap(), 0);
}
