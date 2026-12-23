//! frame 앞단 test (XXIX.3.4, ADR-0124 결정 3).

use std::time::Duration;

use stellar_agent_edit::permission::Confirmation;
use stellar_agent_edit::provenance::UserUiAction;

use super::*;
use crate::app::AppRuntime;
use crate::app_window_tests::{open_project, open_window};
use crate::window_session::test_fixtures::{locks_at, saved_project, sid, TempDir};

const WAIT: Duration = Duration::from_secs(5);

struct App {
    _project: TempDir,
    _locks: TempDir,
    app: AppRuntime,
    window: WindowSessionHandle,
}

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

fn job<T: Send + 'static>(
    f: &App,
    job: impl FnOnce(&mut crate::agent_edit::AgentWindow<'_>) -> T + Send + 'static,
) -> T {
    let mut ticket = f.app.with_agent_edit(f.window, job).unwrap();
    ticket.wait_timeout(WAIT).unwrap().unwrap().unwrap()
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

/// socket 경로 한도(macOS 104 byte) 안의 짧은 임시 디렉터리.
struct ShortDir(std::path::PathBuf);

impl ShortDir {
    fn new(tag: &str) -> ShortDir {
        let path = std::env::temp_dir().join(format!("sfr-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        ShortDir(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for ShortDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 인증·handshake를 마친 실제 IPC 연결 한 쌍(bridge 쪽 session, 앱 쪽 연결)과 listener.
fn ipc_pair(
    tag: &str,
) -> (
    ShortDir,
    stellar_local_ipc::listener::AppListener,
    stellar_local_ipc::handshake::Session,
    stellar_local_ipc::listener::AppConnection,
) {
    use stellar_local_ipc::auth::PeerPolicy;
    use stellar_local_ipc::handshake::connect;
    use stellar_local_ipc::listener::{AppEndpoint, AppListener, ListenerEvent};
    use stellar_local_ipc::nonce::NonceLedger;
    use stellar_local_ipc::registry::{InstanceId, Registry};

    let ipc = ShortDir::new(tag);
    let registry = Registry::at(ipc.path().join("r"), stellar_local_ipc::os::current_uid());
    let endpoint = AppEndpoint::bind(&registry, InstanceId::from_bytes([7; 8])).unwrap();
    let address = endpoint.endpoint().clone();
    let policy = PeerPolicy::for_current_process().unwrap();
    let listener = AppListener::spawn(endpoint, policy.clone()).unwrap();
    let bridge = connect(&address, &policy, &mut NonceLedger::new()).unwrap();
    let connection = match listener.events().recv_timeout(WAIT).unwrap() {
        ListenerEvent::Connected { connection, .. } => connection,
        other => panic!("{other:?}"),
    };
    (ipc, listener, bridge, connection)
}

#[test]
fn connection_monitor_hands_bridge_frames_to_the_front_end() {
    // 검증 기준(ADR-0132 결정 2): 인증·handshake를 마친 실제 IPC 연결에서 감시 스레드가 frame을 앞단에 넘기고, 응답
    // frame을 bridge가 받으며, bridge가 끝나면 종료 event 한 번과 외부 클라이언트 종료 절차(lease 0, 세션 끝)가 있습니다.
    use stellar_local_ipc::session::{CloseCause, ConnectionMonitor, SessionOrigin};

    let f = app("agent-frame-monitor");
    let (_ipc, _listener, mut bridge, connection) = ipc_pair("i1");
    let (events, closed) = std::sync::mpsc::channel();
    let service = FrameConnection::new(
        f.app.agent_io(),
        ConnectionBinding::External {
            window: f.window,
            name: "외부".to_string(),
        },
    )
    .with_deadline(WAIT)
    .with_approval_wait(Duration::from_millis(10));
    let monitor = ConnectionMonitor::serve(
        connection,
        SessionOrigin::External,
        events,
        Box::new(service),
    )
    .unwrap();
    // 앞단이 연결마다 세션을 등록합니다.
    let deadline = std::time::Instant::now() + WAIT;
    let session = loop {
        if let Some(id) = job(&f, |w| w.agent().sessions().active_ids().first().copied()) {
            break id;
        }
        assert!(std::time::Instant::now() < deadline, "세션 등록");
        std::thread::sleep(Duration::from_millis(1));
    };
    let stream = bridge.stream();
    stream.set_nonblocking(false).unwrap();
    stream.set_read_timeout(Some(WAIT)).unwrap();
    // 첫 연결 승인 전 lease 요청은 거부 응답입니다.
    write_frame(stream, &begin(1)).unwrap();
    assert_eq!(
        read_frame(stream).unwrap(),
        Frame::Reply {
            request: 1,
            result: ResultKind::NotTrusted.name().to_string(),
            message: "connection-pending".to_string(),
        }
    );
    job(&f, move |w| {
        let key = w.permission_key(session);
        let store = w.agent.permissions_mut(UserUiAction::from_user_interface());
        store.respond_connection(&key, true).unwrap();
        let Ok(Confirmation::Pending(request)) = store.request(&key, Permission::Propose) else {
            panic!("확인 요청");
        };
        store.respond(&key, request, true).unwrap();
    });
    write_frame(stream, &begin(2)).unwrap();
    assert_eq!(
        read_frame(stream).unwrap(),
        Frame::Reply {
            request: 2,
            result: ResultKind::Rejected.name().to_string(),
            message: "approval-expired".to_string(),
        }
    );
    // 응답 없는 lease 요청은 대기 상한에서 닫혀 세션에 남지 않습니다(XIX.9.5).
    assert!(job(&f, move |w| w
        .agent()
        .sessions()
        .lease(session)
        .is_none()));
    // bridge 종료: 종료 event 한 번, 외부 클라이언트 세션은 연결 종료 요청 하나로 끝납니다.
    drop(bridge);
    let event = closed.recv_timeout(WAIT).unwrap();
    assert_eq!(event.cause, CloseCause::PeerClosed);
    assert_eq!(event.id, monitor.id());
    let deadline = std::time::Instant::now() + WAIT;
    while job(&f, move |w| w.agent().sessions().is_active(session)) {
        assert!(std::time::Instant::now() < deadline, "세션 종료");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(job(&f, |w| w.agent().lease_table().unwrap().is_empty()));
    // drop이 감시 스레드를 join하므로 더 올 event가 없습니다.
    drop(monitor);
    assert!(closed.try_recv().is_err(), "event 1회");
}
