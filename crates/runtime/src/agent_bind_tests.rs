//! attached 결합 단위 test (XIX.9.4, ADR-0139 결정 4): 연결 하나 = 창 하나 = 편집 세션 하나.

use std::time::Duration;

use stellar_agent_edit::provenance::UserUiAction;
use stellar_commands::codec::encode_command;
use stellar_commands::command::Command;

use super::*;
use crate::agent_edit::{project_revision, AgentWindow, WindowAgentEdit};
use crate::app::AppRuntime;
use crate::app_window_tests::{open_project, open_window};
use crate::window_session::test_fixtures::{saved_project, sid, TempDir};

const WAIT: Duration = Duration::from_secs(5);

fn ui() -> UserUiAction {
    UserUiAction::from_user_interface()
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

/// 창 하나의 history 흔적(항목 수, 문서 revision, node 11 이름).
fn trace(app: &AppRuntime, window: WindowSessionHandle) -> (usize, u64, String) {
    on(app, window, |w| {
        (
            w.session().history().history().entries().len(),
            w.session().revision().0,
            w.session()
                .document()
                .unwrap()
                .model()
                .record(sid(11))
                .unwrap()
                .display_name,
        )
    })
}

#[test]
fn attached_edits_change_only_the_bound_window() {
    // 검증 기준(XIX.9.4): 다중 창에서 결합 창 외 history 변화 0. 같은 프로젝트의 창 둘(A, B)을 열고 연결 하나를 A에 묶어
    // 대상 선언 → 승인 → 제안 → 승인 → 완료까지 진행합니다. B의 history 항목 수·문서 revision·node 이름은 그대로입니다.
    let project = saved_project("agent-bind-windows");
    let locks = TempDir::new("agent-bind-windows-locks");
    let app = AppRuntime::start().unwrap();
    let owner = open_project(&app, project.path());
    let (a, _, _) = open_window(&app, owner);
    let (b, _, _) = open_window(&app, owner);
    for window in [a, b] {
        let dir = locks.path().to_path_buf();
        on(&app, window, move |w| {
            *w.agent = WindowAgentEdit::with_lock_dir(dir);
        });
    }
    let before_b = trace(&app, b);
    let before_a = trace(&app, a);

    let mut front = AgentFrontEnd::new(AppAgentHost::new(app.agent_io()));
    let conn = AgentConnection(7);
    let (session, mut started) = front.connect_external(conn, a, "외부").unwrap();
    started
        .wait_timeout(WAIT)
        .unwrap()
        .unwrap()
        .unwrap()
        .unwrap();
    on(&app, a, move |w| {
        let key = w.permission_key(session);
        w.agent
            .permissions_mut(ui())
            .respond_connection(&key, true)
            .unwrap();
    });
    let begin = Frame::BeginEdit {
        request: 1,
        document: sid(1),
        targets: vec![sid(11)],
        externals: Vec::new(),
        description: "이름 정리".to_string(),
    };
    // 대상 선언은 승인 대기로 들어가고 사용자가 A에서 승인합니다.
    let requested = front.handle(conn, begin, WAIT);
    assert!(requested.is_ok(), "{requested:?}");
    let lease = front.lease(conn).expect("앱이 만든 lease");
    on(&app, a, move |w| w.approve_lease(lease, ui()).unwrap());
    let base = on(&app, a, |w| project_revision(w.session()).to_string());
    let command = Command::rename_node(sid(11), "에이전트".to_string());
    let propose = Frame::Propose {
        request: 2,
        base_revision: base,
        document: sid(1),
        commands: vec![(command.kind().name().to_string(), encode_command(&command))],
    };
    let queued = front.handle(conn, propose, WAIT);
    let Ok(AgentReply::Queued(proposal)) = queued else {
        panic!("{queued:?}");
    };
    let applied = app
        .apply_agent_proposal(a, session, proposal, ui())
        .unwrap()
        .recv_timeout(WAIT)
        .unwrap();
    assert_eq!(applied.error, None);
    let completed = front.handle(conn, Frame::Complete { request: 3 }, WAIT);
    assert!(
        matches!(completed, Ok(AgentReply::Completed(_))),
        "{completed:?}"
    );

    let after_a = trace(&app, a);
    assert_eq!(after_a.0, before_a.0 + 1, "결합 창 history 항목 하나");
    assert_eq!(after_a.2, "에이전트");
    assert_eq!(trace(&app, b), before_b, "결합 창 밖 history·문서 변화 0");
    // B 창의 에이전트 상태에도 세션이 없습니다.
    assert!(!on(&app, b, move |w| w
        .agent()
        .sessions()
        .is_active(session)));
}
