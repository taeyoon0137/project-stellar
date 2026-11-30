//! 직접 파일 편집 경고 test (XIX.8.2, ADR-0139 결정 3).
//!
//! terminal의 agent가 MCP 없이 파일을 고친 것을 `stellar apply`(headless 외부 writer)로 흉내 냅니다. 그 변경은 창 session의
//! 외부 변경 반영 경로(`sync_external`)로만 들어오고, 에이전트 출처 색인·승인 경로에는 들어가지 않아야 합니다.

use stellar_agent_edit::agent_history::{EndReason, SessionOrigin};
use stellar_agent_edit::lease::{LeaseState, LeaseTargets};
use stellar_agent_edit::permission::AgentSessionId;
use stellar_commands::id::{CommandId, CommandOrigin};
use stellar_commands::lock::lease::LeaseId;
use stellar_core_types::ids::StableId;
use stellar_ops::apply::{apply, ApplyMode, ApplyRequest, CommandInput};
use stellar_ops::lock::LockPolicy;
use stellar_ops::snapshot::open_snapshot;

use super::*;
use crate::agent_edit::AgentWindow;
use crate::agent_observe::drain;
use crate::window_session::test_fixtures::{identity, saved_project, sid, window, TempDir};
use crate::window_session::{ExternalSync, ProjectWindowSession};

fn ui() -> UserUiAction {
    UserUiAction::from_user_interface()
}

fn session_id() -> AgentSessionId {
    AgentSessionId(sid(720))
}

struct Fixture {
    project: TempDir,
    _agent_locks: TempDir,
    cli_locks: TempDir,
    session: ProjectWindowSession,
    agent: WindowAgentEdit,
}

fn fixture(tag: &str) -> Fixture {
    let project = saved_project(tag);
    let agent_locks = TempDir::new(&format!("{tag}-agent-locks"));
    let cli_locks = TempDir::new(&format!("{tag}-cli-locks"));
    let session = ProjectWindowSession::load(identity(project.path()), window(1)).unwrap();
    let agent = WindowAgentEdit::with_lock_dir(agent_locks.path().to_path_buf());
    Fixture {
        project,
        _agent_locks: agent_locks,
        cli_locks,
        session,
        agent,
    }
}

/// terminal agent의 직접 파일 편집(headless `stellar apply` 쓰기).
fn direct_edit(f: &Fixture, node: u64, name: &str) {
    let request = ApplyRequest {
        base_revision: open_snapshot(f.project.path()).unwrap().revision(),
        document: sid(1),
        commands: vec![CommandInput::Rename {
            node: sid(node),
            name: name.to_string(),
        }],
    };
    apply(
        f.project.path(),
        &request,
        ApplyMode::Write,
        &LockPolicy::Required {
            dir: f.cli_locks.path().to_path_buf(),
        },
    )
    .unwrap();
}

/// 창이 외부 변경을 받아들이고(일반 외부 경로) 상태 게시 앞 관찰을 비웁니다.
fn sync_and_publish(f: &mut Fixture, n: u64) {
    let synced = f
        .session
        .sync_external(CommandId::from_stable_id(StableId::new_v7(n, 0x0e0e, n)));
    assert!(matches!(synced, ExternalSync::Applied { .. }), "{synced:?}");
    drain(&mut AgentWindow::new(&mut f.session, &mut f.agent));
}

fn name(f: &Fixture, node: u64) -> String {
    f.session
        .document()
        .unwrap()
        .model()
        .record(sid(node))
        .unwrap()
        .display_name
}

fn last_origin(f: &Fixture) -> CommandOrigin {
    f.session
        .history()
        .history()
        .entries()
        .last()
        .unwrap()
        .origin
}

fn start(f: &mut Fixture) {
    let mut window = AgentWindow::new(&mut f.session, &mut f.agent);
    window
        .start_session(session_id(), SessionOrigin::ExternalClient, "외부", 1)
        .unwrap();
    drain(&mut window);
}

#[test]
fn no_session_means_no_warning_even_with_external_writes() {
    let mut f = fixture("direct-edit-none");
    assert_eq!(f.agent.direct_edit_warning(), DirectEditWarning::Inactive);
    direct_edit(&f, 12, "외부");
    sync_and_publish(&mut f, 1);
    assert_eq!(name(&f, 12), "외부");
    assert_eq!(f.agent.direct_edit_warning(), DirectEditWarning::Inactive);
}

#[test]
fn direct_edit_during_a_session_takes_the_external_path_and_raises_the_warning() {
    // 검증 기준(XIX.8.2): direct edit fixture가 external path를 씀. 변경은 일반 외부 반영(System 출처 history 항목)으로만
    // 들어오고 에이전트 출처 batch·승인 대기 제안은 0입니다. 경고 상태가 그 사실을 나타냅니다.
    let mut f = fixture("direct-edit-session");
    start(&mut f);
    assert_eq!(
        f.agent.direct_edit_warning(),
        DirectEditWarning::Unprotected { sessions: 1 },
        "활성 세션 동안 상시 안내"
    );
    direct_edit(&f, 12, "터미널");
    sync_and_publish(&mut f, 2);
    assert_eq!(name(&f, 12), "터미널", "외부 변경 반영");
    assert_eq!(
        last_origin(&f),
        CommandOrigin::System,
        "일반 외부 반영 경로"
    );
    assert!(f.agent.provenance().batches().is_empty(), "에이전트 출처 0");
    assert_eq!(f.agent.sessions().pending_proposals(session_id()), 0);
    assert!(
        f.agent.sessions().is_active(session_id()),
        "lease 없는 세션은 유지"
    );
    assert_eq!(
        f.agent.direct_edit_warning(),
        DirectEditWarning::ExternalWriteSeen {
            writes: 1,
            ended_sessions: 0
        }
    );
    // 사용자가 확인하면 상시 안내로 돌아갑니다(문서는 그대로).
    let revision = f.session.revision();
    f.agent.acknowledge_direct_edit(ui());
    assert_eq!(
        f.agent.direct_edit_warning(),
        DirectEditWarning::Unprotected { sessions: 1 }
    );
    assert_eq!(f.session.revision(), revision);
}

#[test]
fn direct_edit_inside_a_lease_bypasses_protection_and_ends_the_session() {
    // lease가 지키는 node를 terminal에서 직접 고치면 lease 판정을 거치지 않고 반영됩니다(우회). 겹침은 반영 뒤 관찰이
    // 알아채 세션을 LeaseConflict로 끝내고(XIX.7.2), 경고는 세션이 끝난 뒤에도 확인 전까지 남습니다.
    let mut f = fixture("direct-edit-lease");
    {
        let mut window = AgentWindow::new(&mut f.session, &mut f.agent);
        window
            .start_session(session_id(), SessionOrigin::ExternalClient, "외부", 1)
            .unwrap();
        let lease = LeaseId(sid(920));
        let targets = LeaseTargets {
            document: sid(1),
            targets: vec![sid(11)],
            externals: Vec::new(),
        };
        window.submit_lease(session_id(), lease, &targets).unwrap();
        assert_eq!(
            window.approve_lease(lease, ui()).unwrap(),
            LeaseState::Granted
        );
        drain(&mut window);
    }
    direct_edit(&f, 11, "lease 밖 쓰기");
    sync_and_publish(&mut f, 3);
    assert_eq!(name(&f, 11), "lease 밖 쓰기", "lease 보호를 우회해 반영");
    assert_eq!(
        f.agent.sessions().end_reason(session_id()),
        Some(EndReason::LeaseConflict)
    );
    assert_eq!(
        f.agent.direct_edit_warning(),
        DirectEditWarning::ExternalWriteSeen {
            writes: 1,
            ended_sessions: 1
        }
    );
    f.agent.acknowledge_direct_edit(ui());
    assert_eq!(f.agent.direct_edit_warning(), DirectEditWarning::Inactive);
}
