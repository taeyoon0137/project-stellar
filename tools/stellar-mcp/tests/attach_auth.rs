//! XIX.1.7 검증: 브리지 측 IPC 상대 인증 실패 fixture에서 데이터 교환 0, 종료 코드가 XXIV.1.2 표와
//! 일치.
//!
//! 빌드된 `stellar-mcp --attach --instance <id>`를 실제 프로세스로 실행합니다. 앱 endpoint는 현재
//! 사용자의 기본 registry(`<사용자 임시 디렉터리>/stellar-ipc-<uid>`)에 테스트마다 고유한 instance
//! id로 엽니다. 기본 registry 디렉터리가 없으면 앱 계약대로 0700으로 만들고 남겨 둡니다.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use crate::support::{bin, spawn};
use stellar_mcp::exit;
use stellar_mcp::ipc::auth::PeerPolicy;
use stellar_mcp::ipc::listener::{AppEndpoint, AppListener, ListenerEvent};
use stellar_mcp::ipc::registry::{InstanceId, Registry};

/// 테스트마다 고유한 instance id(pid + 순번).
fn unique_instance() -> InstanceId {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    InstanceId::parse(&format!(
        "{:08x}{:08x}",
        std::process::id(),
        0xa000_0000 | n
    ))
    .unwrap()
}

fn spawn_attach(instance: &InstanceId, stdin: Stdio) -> Child {
    spawn(
        Command::new(bin())
            .args(["--attach", "--instance", instance.as_str()])
            .env_clear()
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    )
}

/// socket 파일이 생길 때까지 기다립니다.
fn wait_for_socket(path: &Path) {
    use std::os::unix::fs::FileTypeExt;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_socket()) {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("socket이 생기지 않음: {}", path.display());
}

/// `nc`가 연 가짜 앱 endpoint. drop하면 nc를 끝내고 socket 파일을 지웁니다.
struct ForeignEndpoint {
    nc: Child,
    path: PathBuf,
}

impl Drop for ForeignEndpoint {
    fn drop(&mut self) {
        let _ = self.nc.kill();
        let _ = self.nc.wait();
        let _ = std::fs::remove_file(&self.path);
    }
}

#[test]
fn fixture_foreign_endpoint_is_rejected_without_data_exchange() {
    // 같은 사용자의 실제 다른 프로그램(Apple platform binary `/usr/bin/nc`)이 앱 endpoint 자리를
    // 차지합니다. 브리지는 HELLO를 보내기 전에 인증해 거부하고 77(noperm)으로 끝나야 합니다.
    let registry = Registry::for_current_user().unwrap();
    // 앱 계약대로 registry를 준비합니다(AppEndpoint::bind와 같은 0700 생성).
    let probe = AppEndpoint::bind(&registry, unique_instance()).unwrap();
    drop(probe);
    let instance = unique_instance();
    let path = registry.socket_path(&instance).unwrap();
    let nc = spawn(
        Command::new("/usr/bin/nc")
            .arg("-lkU")
            .arg(&path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    );
    let mut foreign = ForeignEndpoint { nc, path };
    wait_for_socket(&foreign.path);

    let output = spawn_attach(&instance, Stdio::null())
        .wait_with_output()
        .unwrap();
    assert_eq!(output.status.code(), Some(i32::from(exit::NOPERM.code)));
    assert!(output.stdout.is_empty(), "MCP stdout 비어 있음");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("(noperm)"), "{stderr}");
    assert!(stderr.contains("서명 요구 사항"), "{stderr}");

    // nc는 받은 data를 stdout에 씁니다. 브리지가 보낸 byte는 0이어야 합니다.
    let _ = foreign.nc.kill();
    let _ = foreign.nc.wait();
    let mut received = Vec::new();
    foreign
        .nc
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut received)
        .unwrap();
    assert!(
        received.is_empty(),
        "가짜 endpoint가 받은 byte: {received:?}"
    );
}

#[test]
fn authenticated_app_attach_serves_mcp_and_ends_on_eof() {
    let registry = Registry::for_current_user().unwrap();
    let instance = unique_instance();
    let endpoint = AppEndpoint::bind(&registry, instance.clone()).unwrap();
    let app = AppListener::spawn(endpoint, PeerPolicy::for_current_process().unwrap()).unwrap();

    let mut child = spawn_attach(&instance, Stdio::piped());
    {
        let mut stdin = child.stdin.take().unwrap();
        stdin
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n")
            .unwrap();
    }
    let output = child.wait_with_output().unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n"
    );
    assert!(stderr.contains("인증 후 연결했습니다"), "{stderr}");
    match app.events().recv_timeout(Duration::from_secs(10)).unwrap() {
        ListenerEvent::Connected { connection, .. } => {
            assert_eq!(connection.peer().euid, stellar_mcp::ipc::os::current_uid());
        }
        other => panic!("{other:?}"),
    }
}
