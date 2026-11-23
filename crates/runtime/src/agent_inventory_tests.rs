//! 변경 불가 대상 쓰기 경로 inventory (XIX.9.7, ADR-0005 §3 변경 불가 경로, ADR-0139 결정 6).
//!
//! MCP tool과 IPC 메시지 가운데 다음 상태를 쓰는 수단이 없어야 합니다: 프로젝트 신뢰(XVI.7), 권한 상태(XIX.3), 다른 세션의
//! lease, 에이전트 모드, 앱 설정, terminal profile, 에이전트 변경 출처 표시·되돌리기(XIX.6.7~XIX.6.10), 명령줄 설치 상태(XXIV.5).
//!
//! 1. **종류 inventory**: IPC frame 종류와 앱 I/O 요청 종류를 빠짐없이 나열합니다(새 종류가 생기면 match가 깨져 이 test를 다시
//!    봐야 함). 각 종류가 바꾸는 상태는 자기 세션 등록·자기 lease 요청·자기 제안·자기 완료·자기 대기 요청 닫기뿐입니다.
//! 2. **호출 표지 inventory**: IPC를 받아 처리하는 앱 제품 코드(`agent_io`, `agent_frame`, `agent_attached`)와 IPC transport
//!    (`stellar-local-ipc`), bridge 제품 코드(`stellar-mcp-core`, `stellar-mcp`, `stellar-agent-protocol`)의 코드 줄(주석·단위
//!    test 제외)에 위 상태를 쓰는 호출 표지가 0입니다. 사용자 UI 전용 동작을 여는 `UserUiAction::from_user_interface`도 0입니다.
//! 3. **다른 세션의 lease**: frame에는 lease·세션 id가 없고 앞단이 연결의 것만 쓰므로, 다른 연결이 그 lease를 완료·사용할 수
//!    없음을 실제 두 연결로 확인합니다.

use std::path::{Path, PathBuf};
use std::time::Duration;

use stellar_agent_edit::lease::LeaseState;
use stellar_agent_edit::provenance::UserUiAction;
use stellar_local_ipc::frame::Frame;

use super::*;
use crate::agent_edit::WindowAgentEdit;
use crate::agent_frame::AgentFrontEnd;
use crate::agent_io::{AgentReply, AgentRequest};
use crate::app::AppRuntime;
use crate::app_window_tests::{open_project, open_window};
use crate::window_session::test_fixtures::{saved_project, sid, TempDir};

const WAIT: Duration = Duration::from_secs(5);

/// 변경 불가 대상을 쓰는 호출 표지(대상, 표지).
const WRITE_MARKERS: &[(&str, &str)] = &[
    ("사용자 UI 전용 동작", "UserUiAction::from_user_interface"),
    ("권한 상태", "permissions_mut("),
    ("권한 상태", ".respond_connection("),
    ("권한 상태", ".revoke("),
    ("권한·승인 응답", "ApprovalStore"),
    ("프로젝트 신뢰", "TrustStore"),
    ("프로젝트 신뢰", ".grant("),
    ("프로젝트 신뢰", ".forget("),
    ("에이전트 모드", "change_mode"),
    ("에이전트 모드", "change_hosted_mode"),
    ("에이전트 모드", ".set_mode("),
    ("lease 승인(사용자 UI)", "approve_lease"),
    ("lease 거부(사용자 UI)", "deny_lease"),
    ("제안 적용·거부(사용자 UI)", "apply_proposal"),
    ("제안 적용·거부(사용자 UI)", "reject_proposal"),
    ("출처 표시", ".keep("),
    ("출처 표시", "keep_provenance"),
    ("출처 표시", "clear_provenance"),
    ("되돌리기", "apply_revert"),
    ("되돌리기", "revert_batch"),
    ("되돌리기", "revert_session"),
    ("직접 편집 경고 확인", "acknowledge_direct_edit"),
    ("앱 설정", "AppSettings"),
    ("앱 설정", "set_setting"),
    ("terminal profile", "TerminalProfile"),
    ("terminal profile", "save_profile"),
    ("명령줄 설치 상태", "install_command_line"),
    ("명령줄 설치 상태", "CommandLineInstall"),
];

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `dir` 아래 제품 Rust 파일(`tests` 디렉터리·`*_tests.rs` 제외).
fn product_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if path.is_dir() {
            if !matches!(name, "tests" | "target" | "fixtures") {
                product_files(&path, out);
            }
        } else if name.ends_with(".rs") && !name.ends_with("_tests.rs") && name != "tests.rs" {
            out.push(path);
        }
    }
}

/// 코드 줄(주석 제거, 첫 `#[cfg(test)]` 뒤 단위 test 제외).
fn code_lines(path: &Path) -> Vec<(usize, String)> {
    let text = std::fs::read_to_string(path).unwrap();
    text.lines()
        .take_while(|line| line.trim() != "#[cfg(test)]")
        .enumerate()
        .map(|(n, line)| {
            let code = line.find("//").map_or(line, |at| &line[..at]);
            (n + 1, code.to_string())
        })
        .filter(|(_, line)| !line.trim().is_empty())
        .collect()
}

fn hits(files: &[PathBuf]) -> Vec<String> {
    let mut out = Vec::new();
    for file in files {
        for (n, line) in code_lines(file) {
            for (target, marker) in WRITE_MARKERS {
                if line.contains(marker) {
                    out.push(format!("{}:{n}: {target} ({marker})", file.display()));
                }
            }
        }
    }
    out
}

#[test]
fn mcp_and_ipc_paths_have_no_write_means_for_immutable_targets() {
    // 검증 기준(XIX.9.7): 변경 불가 대상 쓰기 경로 inventory 0.
    let root = repo();
    let ipc_handlers: Vec<PathBuf> = ["agent_io.rs", "agent_frame.rs", "agent_attached.rs"]
        .iter()
        .map(|name| root.join("crates/runtime/src").join(name))
        .collect();
    let mut files = ipc_handlers.clone();
    for dir in [
        "crates/local-ipc/src",
        "crates/mcp-core/src",
        "crates/agent-protocol/src",
        "tools/stellar-mcp/src",
    ] {
        let before = files.len();
        product_files(&root.join(dir), &mut files);
        assert!(files.len() > before, "{dir} 제품 파일 없음");
    }
    assert!(files.len() > 30, "검사 파일 수 {}", files.len());
    let found = hits(&files);
    assert!(found.is_empty(), "변경 불가 대상 쓰기 표지: {found:#?}");
    // 표지 검사가 실제로 찾는지(빈 검사 방지): 사용자 UI 경로 파일에는 표지가 있습니다.
    let ui = hits(&[root.join("crates/runtime/src/agent_edit.rs")]);
    assert!(!ui.is_empty(), "검사기가 표지를 찾지 못함");
}

/// 앱 I/O 요청이 바꾸는 상태(자기 세션 범위). 새 요청 종류가 생기면 match가 깨집니다.
fn request_scope(request: &AgentRequest) -> &'static str {
    match request {
        AgentRequest::Start { .. } => "자기 세션 등록(첫 연결 승인 대기 생성, 응답은 사용자 UI)",
        AgentRequest::BeginEdit { .. } => "자기 lease 요청(승인 대기, 잠금은 사용자 승인 뒤)",
        AgentRequest::Propose { .. } => "자기 lease의 제안(승인 대기, 적용은 사용자 승인 뒤)",
        AgentRequest::Complete { .. } => "자기 진행 중 편집 완료",
        AgentRequest::Bound { .. } => "자기 앱 시작 세션 결합 기록",
        AgentRequest::Disconnected { .. } => "자기 연결 종료 절차",
        AgentRequest::End { .. } => "자기 세션 종료 절차",
        AgentRequest::Status { .. } => "자기 대기 대상 조회(쓰기 없음)",
        AgentRequest::Expire { .. } => "자기 대기 요청을 거부로 닫음",
    }
}

/// IPC frame 종류와 그 frame이 싣는 값. lease·세션·권한·모드 필드가 없습니다. 새 종류가 생기면 match가 깨집니다.
fn frame_fields(frame: &Frame) -> &'static [&'static str] {
    match frame {
        Frame::BeginEdit {
            request: _,
            document: _,
            targets: _,
            externals: _,
            description: _,
        } => &["request", "document", "targets", "externals", "description"],
        Frame::Propose {
            request: _,
            base_revision: _,
            document: _,
            commands: _,
        } => &["request", "base_revision", "document", "commands"],
        Frame::Complete { request: _ } => &["request"],
        Frame::Reply {
            request: _,
            result: _,
            message: _,
        } => &["request", "result", "message"],
    }
}

#[test]
fn every_frame_and_request_kind_is_scoped_to_its_own_session() {
    let frames = [
        Frame::BeginEdit {
            request: 1,
            document: sid(1),
            targets: vec![sid(11)],
            externals: Vec::new(),
            description: String::new(),
        },
        Frame::Propose {
            request: 2,
            base_revision: "g0".into(),
            document: sid(1),
            commands: Vec::new(),
        },
        Frame::Complete { request: 3 },
        Frame::Reply {
            request: 4,
            result: "ok".into(),
            message: String::new(),
        },
    ];
    for frame in &frames {
        for field in frame_fields(frame) {
            for forbidden in [
                "lease",
                "session",
                "permission",
                "mode",
                "trust",
                "provenance",
            ] {
                assert!(!field.contains(forbidden), "{frame:?}: {field}");
            }
        }
    }
    let scopes: Vec<&str> = [
        AgentRequest::Complete {
            session: stellar_agent_edit::permission::AgentSessionId(sid(1)),
            entry_id: stellar_commands::id::CommandId::from_stable_id(sid(2)),
        },
        AgentRequest::Status {
            session: stellar_agent_edit::permission::AgentSessionId(sid(1)),
            target: crate::agent_wait::PendingTarget::Lease(
                stellar_commands::lock::lease::LeaseId(sid(3)),
            ),
        },
    ]
    .iter()
    .map(request_scope)
    .collect();
    assert!(scopes.iter().all(|scope| scope.starts_with("자기")));
}

#[test]
fn another_connection_cannot_use_or_complete_a_foreign_lease() {
    // 다른 세션의 lease: 연결 B는 연결 A의 lease를 이름으로 댈 수 없습니다(frame에 lease 필드 없음). B의 완료·제안은 B 세션의
    // 것만 보고, A의 lease는 그대로입니다.
    let project = saved_project("agent-inventory-lease");
    let locks = TempDir::new("agent-inventory-lease-locks");
    let app = AppRuntime::start().unwrap();
    let owner = open_project(&app, project.path());
    let (window, _, _) = open_window(&app, owner);
    let dir = locks.path().to_path_buf();
    app.with_agent_edit(window, move |w| {
        *w.agent = WindowAgentEdit::with_lock_dir(dir);
    })
    .unwrap()
    .wait_timeout(WAIT)
    .unwrap()
    .unwrap()
    .unwrap();
    let mut front = AgentFrontEnd::new(AppAgentHost::new(app.agent_io()));
    let mut connect = |conn: AgentConnection| {
        let (session, mut started) = front.connect_external(conn, window, "외부").unwrap();
        started
            .wait_timeout(WAIT)
            .unwrap()
            .unwrap()
            .unwrap()
            .unwrap();
        app.with_agent_edit(window, move |w| {
            let key = w.permission_key(session);
            w.agent
                .permissions_mut(UserUiAction::from_user_interface())
                .respond_connection(&key, true)
                .unwrap();
        })
        .unwrap()
        .wait_timeout(WAIT)
        .unwrap()
        .unwrap()
        .unwrap();
        session
    };
    let (a, b) = (AgentConnection(1), AgentConnection(2));
    let session_a = connect(a);
    connect(b);
    let begin = Frame::BeginEdit {
        request: 1,
        document: sid(1),
        targets: vec![sid(11)],
        externals: Vec::new(),
        description: String::new(),
    };
    let granted = crate::agent_frame::tests::while_user(
        &app,
        window,
        crate::agent_frame::tests::approve_waiting_lease,
        || front.handle(a, begin, WAIT),
    );
    assert_eq!(granted, Ok(AgentReply::LeaseRequested(LeaseState::Granted)));
    let lease_a = front.lease(a).unwrap();
    // B의 완료·제안은 B에 진행 중 편집이 없어 거부됩니다(A의 lease를 쓰지 않음).
    assert_eq!(
        front.handle(b, Frame::Complete { request: 2 }, WAIT),
        Err(HostRefusal::new(ResultKind::NotFound, "no-edit"))
    );
    assert_eq!(
        front.handle(
            b,
            Frame::Propose {
                request: 3,
                base_revision: "g0".into(),
                document: sid(1),
                commands: Vec::new(),
            },
            WAIT
        ),
        Err(HostRefusal::new(ResultKind::NotFound, "no-edit"))
    );
    let held = app
        .with_agent_edit(window, move |w| {
            (
                w.agent().sessions().lease(session_a),
                w.agent().lease_table().unwrap().get(lease_a).is_some(),
            )
        })
        .unwrap()
        .wait_timeout(WAIT)
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(held, (Some(lease_a), true), "A의 lease 그대로");
}
