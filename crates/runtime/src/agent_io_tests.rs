//! 에이전트 I/O 스레드 코어 test (XXIX.3.4, ADR-0112 결정 5).

use std::time::Duration;

use stellar_agent_edit::agent_history::SessionOrigin;
use stellar_agent_edit::lease::LeaseTargets;
use stellar_agent_edit::permission::AgentSessionId;
use stellar_agent_edit::provenance::UserUiAction;
use stellar_commands::id::CommandId;
use stellar_commands::lock::lease::LeaseId;
use stellar_core_types::ids::StableId;
use stellar_ops::apply::CommandInput;
use stellar_ops::revision::ProjectRevision;

use super::*;
use crate::app::agent_connections::ConnectionDecision;
use crate::app::AppRuntime;
use crate::app_window_tests::{open_project, open_window};
use crate::window_session::test_fixtures::{locks_at, saved_project, sid, TempDir};

const WAIT: Duration = Duration::from_secs(5);

fn session() -> AgentSessionId {
    AgentSessionId(sid(700))
}

fn lease() -> LeaseId {
    LeaseId(sid(900))
}

fn command_id(n: u64) -> CommandId {
    CommandId::from_stable_id(StableId::new_v7(n, 0x0b0b, n))
}

fn rename(base: ProjectRevision, document: StableId, node: u64, name: &str) -> ApplyRequest {
    ApplyRequest {
        base_revision: base,
        document,
        commands: vec![CommandInput::Rename {
            node: sid(node),
            name: name.into(),
        }],
    }
}

fn reply(mut ticket: AgentTicket) -> Result<AgentReply, AgentIoError> {
    ticket
        .wait_timeout(WAIT)
        .unwrap()
        .expect("시간 안에 처리")
        .map_err(AgentIoError::from)?
}

struct App {
    _project: TempDir,
    _locks: TempDir,
    app: AppRuntime,
    window: WindowSessionHandle,
}

/// 창 하나를 연 runtime. 에이전트 lease 조정 디렉터리는 임시 디렉터리입니다.
fn app(tag: &str) -> App {
    let project = saved_project(tag);
    let locks = TempDir::new(&format!("{tag}-locks"));
    let app = AppRuntime::start().unwrap();
    let owner = open_project(&app, project.path());
    let (window, _, _) = open_window(&app, owner);
    app.trust_in(owner, locks.path());
    let dir = locks.path().to_path_buf();
    let mut ticket = app
        .with_agent_edit(window, move |agent| {
            agent.session.set_lock_dir(locks_at(&dir));
        })
        .unwrap();
    ticket.wait_timeout(WAIT).unwrap().unwrap().unwrap();
    App {
        _project: project,
        _locks: locks,
        app,
        window,
    }
}

/// 창이 열어 둔 저장 generation revision(에이전트가 읽은 기준).
fn base(app: &App) -> ProjectRevision {
    let mut ticket = app
        .app
        .with_agent_edit(app.window, |agent| {
            crate::agent_edit::project_revision(agent.session())
        })
        .unwrap();
    ticket.wait_timeout(WAIT).unwrap().unwrap().unwrap()
}

/// 사용자가 첫 연결을 승인합니다(앱 UI 경로).
fn approve_connection(app: &App, session: AgentSessionId) {
    let connections = app.app.agent_connections(app.window);
    for decision in [
        ConnectionDecision::Approve,
        ConnectionDecision::AllowProposals,
    ] {
        assert_eq!(connections.decide(session.0, decision), Ok(()));
    }
}

/// `until`이 참이 될 때까지 최대 [`WAIT`] 기다립니다.
fn wait_for(mut until: impl FnMut() -> bool) -> bool {
    let deadline = std::time::Instant::now() + WAIT;
    while std::time::Instant::now() < deadline {
        if until() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    until()
}

#[test]
fn revert_through_the_runtime_job_is_autosaved() {
    // 검증 기준(XXIX.3.1 엔진 부분, ADR-0112 결정 4): 앱 사용자 UI의 되돌리기는 job 뒤 상태 게시로 자동 저장 예약에
    // 들어가 다음 자동 저장에 기록됩니다(자동 저장 경로를 따로 두지 않음).
    let mut f = app("agent-io-revert-autosave");
    f.app
        .enable_autosave_with(stellar_project::autosave::AutosavePolicy {
            debounce: Duration::from_millis(5),
            max_delay: Duration::from_millis(50),
            app_deactivate_flush: stellar_project::autosave::FlushPolicy {
                timeout: Duration::from_millis(500),
            },
            window_close_flush: stellar_project::autosave::FlushPolicy {
                timeout: Duration::from_millis(5_000),
            },
        });
    let io = f.app.agent_io();
    let send = |request: AgentRequest| reply(io.submit(f.window, request).unwrap());
    send(AgentRequest::Start {
        session: session(),
        origin: SessionOrigin::ExternalClient,
        name: "외부".into(),
    })
    .unwrap();
    approve_connection(&f, session());
    send(AgentRequest::BeginEdit {
        session: session(),
        lease: lease(),
        targets: LeaseTargets {
            document: sid(1),
            targets: vec![sid(11)],
            externals: Vec::new(),
        },
    })
    .unwrap();
    let ui = UserUiAction::from_user_interface;
    let mut approved = f
        .app
        .with_agent_edit(f.window, move |agent| agent.approve_lease(lease(), ui()))
        .unwrap();
    approved
        .wait_timeout(WAIT)
        .unwrap()
        .unwrap()
        .unwrap()
        .unwrap();
    let Ok(AgentReply::Queued(proposal)) = send(AgentRequest::Propose {
        session: session(),
        lease: lease(),
        id: command_id(1),
        request: rename(base(&f), sid(1), 11, "에이전트"),
    }) else {
        panic!("제안 대기");
    };
    let mut applied = f
        .app
        .with_agent_edit(f.window, move |agent| {
            agent.apply_proposal(session(), proposal, ui())
        })
        .unwrap();
    let batch = applied
        .wait_timeout(WAIT)
        .unwrap()
        .unwrap()
        .unwrap()
        .unwrap();
    send(AgentRequest::Complete {
        session: session(),
        entry_id: command_id(2),
    })
    .unwrap();
    let window = f.window;
    let state = |app: &AppRuntime| app.state().window(window).unwrap().clone();
    assert!(
        wait_for(|| !state(&f.app).has_unsaved_changes),
        "적용한 제안이 먼저 자동 저장됩니다"
    );
    let saved = state(&f.app).generation;
    // 되돌리기 미리보기 승인 → 적용. job이 끝나면 상태 게시가 자동 저장을 예약합니다.
    let mut reverted = f
        .app
        .with_agent_edit(f.window, move |agent| {
            let preview = agent.preview_revert(
                stellar_agent_edit::provenance::ProvenanceScope::Batch(batch),
                &std::collections::BTreeSet::new(),
                || stellar_ops::validate::Definitions::Failed("정의 없음"),
            )?;
            agent.apply_revert(&preview, command_id(3), ui())
        })
        .unwrap();
    reverted
        .wait_timeout(WAIT)
        .unwrap()
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(
        wait_for(|| {
            let now = state(&f.app);
            !now.has_unsaved_changes && now.generation > saved
        }),
        "되돌리기가 다음 자동 저장에 기록됩니다"
    );
    let mut names = f.app.agent_history_names(f.window).unwrap();
    assert_eq!(
        names.wait_timeout(WAIT).unwrap().unwrap().unwrap().undo,
        Some("에이전트 변경 되돌리기")
    );
}

/// Allowing a proposal writes exactly what the user read: an edit elsewhere keeps the review open, an older review and a
/// late answer write nothing.
#[test]
fn only_the_last_review_of_a_waiting_proposal_can_be_allowed() {
    let f = app("agent-io-review");
    let io = f.app.agent_io();
    let send = |request: AgentRequest| reply(io.submit(f.window, request).unwrap());
    send(AgentRequest::Start {
        session: session(),
        origin: SessionOrigin::ExternalClient,
        name: "client".into(),
    })
    .unwrap();
    approve_connection(&f, session());
    let window = f.app.agent_connections(f.window);
    let field = |text: &str, name: &str| -> StableId {
        let start = text.find(&format!("\"{name}\":\"")).expect(name) + name.len() + 4;
        text[start..start + 36].parse().unwrap()
    };
    send(AgentRequest::BeginEdit {
        session: session(),
        lease: lease(),
        targets: LeaseTargets {
            document: sid(1),
            targets: vec![sid(11)],
            externals: Vec::new(),
        },
    })
    .unwrap();
    let lock = field(&window.requests().unwrap(), "id");
    let review = window.review(lock).unwrap();
    assert!(review.contains("첫 화면"), "{review}");
    assert_eq!(window.allow(lock, field(&review, "review")), Ok(()));

    let propose = |n: u64| {
        let request = rename(base(&f), sid(1), 11, &format!("name {n}"));
        send(AgentRequest::Propose {
            session: session(),
            lease: lease(),
            id: command_id(n),
            request,
        })
        .unwrap();
        field(&window.requests().unwrap(), "id")
    };
    let change = propose(1);
    let old = field(&window.review(change).unwrap(), "review");
    let review = window.review(change).unwrap();
    assert!(review.contains(r#""new":"name 1""#), "{review}");
    f.app
        .with_agent_edit(f.window, |agent| {
            use crate::window_session::test_fixtures::rename;
            let edit = rename(agent.session.document().unwrap(), 50, 12, "elsewhere");
            agent.session.apply(&edit, 0).unwrap();
        })
        .unwrap()
        .wait()
        .unwrap()
        .unwrap();
    use crate::app::agent_connections::ConnectionError;
    assert_eq!(window.allow(change, old), Err(ConnectionError::Changed));
    let review = field(&review, "review");
    assert_eq!(window.allow(change, review), Ok(()));
    let again = window.allow(change, review);
    assert_eq!(again, Err(ConnectionError::UnknownRequest));

    let refused = propose(2);
    let review = field(&window.review(refused).unwrap(), "review");
    assert_eq!(window.refuse(refused), Ok(()));
    let late = window.allow(refused, review);
    assert_eq!(late, Err(ConnectionError::UnknownRequest));
    let name = f.app.with_agent_edit(f.window, |agent| {
        let model = agent.session.document().unwrap().model();
        model.to_records().unwrap().nodes
    });
    let nodes = name.unwrap().wait().unwrap().unwrap();
    let node = nodes.iter().find(|node| node.id == sid(11)).unwrap();
    assert_eq!(node.display_name, "name 1");
}
