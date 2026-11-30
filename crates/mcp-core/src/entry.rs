//! stellar-mcp 실행 흐름: 인자 해석, backend 선택, 서버 실행 (XIX.1.1, XIX.9.1).
//!
//! 실행 파일(`tools/stellar-mcp`)은 표준 입출력 handle만 열어 [`run`]을 부릅니다(ADR-0005 §3: 실행 파일은
//! 진입점만 갖습니다). 인자 없이 실행하면 stdin/stdout으로 MCP JSON-RPC를 처리합니다. stdout에는 protocol 메시지만
//! 쓰므로 도움말과 사용법 오류도 stderr에 씁니다.
//!
//! - `--attach [--instance <id>]`(XIX.1.7): MCP 세션을 시작하기 전에 실행 중 앱을 골라 앱 측과 같은
//!   기준으로 인증하고 handshake합니다([`crate::attach`]). 실패하면 앱에 아무것도 보내지 않고
//!   XXIV.1.2 표의 종료 코드로 끝납니다.
//! - `--project <절대 경로> [--instance <id>]`(XIX.9.4): 세션 시작 때 실행 중 앱 endpoint를 실시간으로 검증해 성공하면
//!   attached backend, 앱이 없거나 검증에 실패하면 headless 읽기 backend로 고르고 고정합니다
//!   ([`crate::attached_backend`] 선택 표).
//! - `--connection-info`(XIX.9.8): MCP 서버를 실행하지 않고 client 등록 정보 JSON 한 줄을 stdout에
//!   쓰고 끝납니다([`crate::connection_info`]). 파일을 만들거나 바꾸지 않습니다.
//!
//! 종료(XIX.1.9): stdin EOF(MCP stdio의 정상 종료 신호)나 부모 프로세스 종료를 감지하면 스스로
//! 끝납니다. 부모 종료는 [`crate::parent`]의 `kqueue` 감시 thread가 감지합니다.
//!
//! 종료 코드는 XXIV.1.2 표([`crate::exit`])를 따릅니다: 0 정상 종료(입력 끝·부모 종료·연결
//! 정보 출력), 64 사용법 오류, 69 앱 없음, 70 내부 오류(부모 감시 시작 실패 포함), 74 입출력 오류,
//! 75 응답 시간 초과, 76 IPC protocol 오류, 77 IPC 상대 인증 실패, 78 설정 오류.

use std::io::{self, BufRead, Write};

use crate::connection_info;
use crate::exit::{self, Exit};
use crate::json;
use crate::log::Logger;
use crate::protocol::ProtocolConfig;
use crate::server;

/// 프로젝트 루트의 manifest 파일 이름.
const MANIFEST: &str = "stellar.yaml";

const USAGE: &str = "사용법: stellar-mcp [--attach [--instance <id>] | --project <절대 경로> [--instance <id>] | --headless --project <절대 경로> | --connection-info --project <프로젝트 경로>]\n\n\
    인자 없이 실행하면 stdin/stdout으로 MCP JSON-RPC 2.0 메시지(한 줄에 하나)를 처리합니다.\n\
    stdout에는 protocol 메시지만 쓰고, 로그와 이 도움말은 stderr에 씁니다.\n\
    stdin이 닫히거나 실행한 부모 프로세스가 끝나면 스스로 종료합니다.\n\n\
    --attach           실행 중 Stellar 앱을 인증하고 연결한 뒤 MCP 세션을 시작합니다.\n\
    \x20                  앱이 여러 개이면 --instance <id>(소문자 16진수 16자)로 고릅니다.\n\
    --project <절대 경로>  실행 중 앱을 실시간으로 검증해 되면 앱에 붙고(편집), 아니면 그 프로젝트의 읽기 세션을 시작합니다.\n\
    --headless --project <절대 경로>  신뢰한 프로젝트 루트 하나로 읽기 세션을 시작합니다.\n\
    --connection-info --project <프로젝트 경로>  MCP client 등록 정보(transport, command, args, env)를 JSON 한 줄로\n\
    \x20                  stdout에 씁니다. 다른 도구의 설정은 바꾸지 않습니다.\n";

/// 실행 방식.
enum Mode {
    /// MCP stdio 서버(앱 없음).
    Serve,
    /// 실행 중 앱에 연결한 MCP stdio 서버(XIX.1.7). 값은 지정 instance id 원문입니다.
    Attach(Option<String>),
    /// 실행 인자로 고정한 신뢰 프로젝트 루트의 읽기 전용 세션(ADR-0005 §3).
    Headless(std::path::PathBuf),
    /// 세션 시작 때 endpoint 실시간 검증으로 attached·headless를 고름(XIX.9.4). 값은 프로젝트와 instance id 원문입니다.
    Select(std::path::PathBuf, Option<String>),
    /// client 등록 정보 출력(XIX.9.8).
    ConnectionInfo(std::path::PathBuf),
}

/// 인자 해석 실패.
#[derive(Debug, PartialEq, Eq)]
enum ArgError {
    /// 알 수 없는 인자 조합.
    Unknown,
    /// `--connection-info`에 등록할 프로젝트가 없습니다.
    ConnectionInfoNeedsProject,
}

/// 인자를 해석합니다. 도움말이면 `Ok(None)`입니다.
fn parse_args(args: &[std::ffi::OsString]) -> Result<Option<Mode>, ArgError> {
    let text: Option<Vec<&str>> = args.iter().map(|a| a.to_str()).collect();
    let Some(text) = text else {
        return Err(ArgError::Unknown);
    };
    Ok(Some(match text.as_slice() {
        [] => Mode::Serve,
        ["--help" | "-h"] => return Ok(None),
        [flag] if *flag == connection_info::FLAG => {
            return Err(ArgError::ConnectionInfoNeedsProject)
        }
        [flag, "--project", root] if *flag == connection_info::FLAG => {
            Mode::ConnectionInfo(std::path::PathBuf::from(root))
        }
        ["--attach"] => Mode::Attach(None),
        ["--headless", "--project", root] => Mode::Headless(std::path::PathBuf::from(root)),
        ["--project", root] => Mode::Select(std::path::PathBuf::from(root), None),
        ["--project", root, "--instance", id] => {
            Mode::Select(std::path::PathBuf::from(root), Some((*id).to_string()))
        }
        ["--attach", "--instance", id] => Mode::Attach(Some((*id).to_string())),
        _ => return Err(ArgError::Unknown),
    }))
}

/// 부모 프로세스 종료를 감시합니다(XIX.1.9). 감시를 시작할 수 없으면 종료 상태를 반환합니다.
#[cfg(target_os = "macos")]
fn watch_parent(log: &mut Logger<io::Stderr>) -> Result<(), Exit> {
    use crate::parent::{self, Watch};

    let on_exit = || {
        Logger::new(io::stderr()).info("부모 프로세스 종료를 감지해 종료합니다");
        std::process::exit(i32::from(exit::OK.code));
    };
    match parent::watch_parent(on_exit) {
        Ok(Watch::Watching(pid)) => {
            log.info(&format!("부모 프로세스 감시 시작(pid {pid})"));
            Ok(())
        }
        Ok(Watch::NoParent) => {
            log.info("부모가 launchd라 stdin 종료로만 끝납니다");
            Ok(())
        }
        Ok(Watch::ParentGone) => {
            log.info("부모 프로세스가 이미 종료되어 끝냅니다");
            Err(exit::OK)
        }
        Err(e) => {
            log.error(&format!("부모 프로세스 감시를 시작할 수 없습니다: {e}"));
            Err(exit::SOFTWARE)
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn watch_parent(_log: &mut Logger<io::Stderr>) -> Result<(), Exit> {
    // Windows·기타 OS 지원은 ADR-0006에 따라 보류합니다.
    Ok(())
}

/// `--instance` 원문을 해석합니다.
#[cfg(target_os = "macos")]
fn wanted_instance(
    instance: Option<&str>,
    log: &mut Logger<io::Stderr>,
) -> Result<Option<stellar_local_ipc::registry::InstanceId>, Exit> {
    use stellar_local_ipc::registry::InstanceId;
    match instance.map(InstanceId::parse) {
        None => Ok(None),
        Some(Some(id)) => Ok(Some(id)),
        Some(None) => {
            log.error("--instance는 소문자 16진수 16자여야 합니다");
            Err(exit::USAGE)
        }
    }
}

/// handshake를 마친 앱 연결로 attached 서버를 만듭니다(XIX.9.4). 연결 감시 스레드가 응답 frame을 넘기고, 앱이 연결을
/// 닫으면 이 bridge의 하나뿐인 세션도 끝냅니다(XIX.1.4).
#[cfg(target_os = "macos")]
fn attached_server(
    session: &mut stellar_local_ipc::handshake::Session,
    log: &mut Logger<io::Stderr>,
) -> Result<server::Server, Exit> {
    use crate::attached::{AttachedLink, LinkEnd};
    use crate::attached_backend::AttachedBackend;

    let on_end = |end: LinkEnd| {
        let status = end.exit();
        Logger::new(io::stderr()).warn(&format!("{end}: MCP 세션을 끝냅니다({})", status.name));
        std::process::exit(i32::from(status.code));
    };
    let link = session
        .stream()
        .try_clone()
        .and_then(|stream| {
            AttachedLink::watched(
                stream,
                stellar_agent_protocol::limits::CALL_DEADLINE,
                on_end,
            )
        })
        .map_err(|e| {
            log.error(&format!("앱 연결 감시를 시작할 수 없습니다: {e}"));
            exit::SOFTWARE
        })?;
    Ok(server::Server::attached(AttachedBackend::new(link)))
}

/// 실행 중 앱을 인증하고 연결한 뒤 attached 서버를 만듭니다(XIX.1.7, XIX.9.4). 연결은 MCP 세션이 끝날 때까지 유지합니다.
#[cfg(target_os = "macos")]
fn attach(
    instance: Option<&str>,
    log: &mut Logger<io::Stderr>,
) -> Result<(server::Server, stellar_local_ipc::handshake::Session), Exit> {
    use stellar_local_ipc::nonce::NonceLedger;

    let wanted = wanted_instance(instance, log)?;
    match crate::attach::attach(wanted.as_ref(), &mut NonceLedger::new()) {
        Ok((endpoint, mut session)) => {
            log.info(&format!(
                "Stellar 앱 instance {}에 인증 후 연결했습니다",
                endpoint.instance
            ));
            let server = attached_server(&mut session, log)?;
            Ok((server, session))
        }
        Err(e) => {
            let status = e.exit();
            log.error(&format!(
                "Stellar 앱에 연결할 수 없습니다({}): {e}",
                status.name
            ));
            Err(status)
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn attach(
    _instance: Option<&str>,
    log: &mut Logger<io::Stderr>,
) -> Result<(server::Server, ()), Exit> {
    log.error("--attach는 macOS에서만 지원합니다(ADR-0006)");
    Err(exit::UNAVAILABLE)
}

/// 세션 시작 backend 선택(XIX.9.4, [`crate::attached_backend`] 선택 표). 검증한 앱이면 attached, 앱이 없거나 검증에
/// 실패하면 `project`의 headless 읽기 backend입니다. 앱이 시작한 bridge(결합 token 있음)는 fallback하지 않습니다.
#[cfg(target_os = "macos")]
fn select(
    project: &std::path::Path,
    instance: Option<&str>,
    log: &mut Logger<io::Stderr>,
) -> Result<
    (
        server::Server,
        Option<stellar_local_ipc::handshake::Session>,
    ),
    Exit,
> {
    use crate::attached_backend::{route, select_with, SelectReason, Selected};
    use stellar_local_ipc::nonce::NonceLedger;

    let wanted = wanted_instance(instance, log)?;
    let bound = std::env::var_os(stellar_local_ipc::binding::BINDING_ENV).is_some();
    let mut ledger = NonceLedger::new();
    let selected = select_with(
        || crate::attach::attach(wanted.as_ref(), &mut ledger),
        route,
        crate::attach::AttachError::exit,
        || crate::headless::Headless::select(project),
        bound,
    );
    let (selected, reason) = match selected {
        Ok(selected) => selected,
        Err(status) => {
            log.error(&format!(
                "backend를 고를 수 없습니다({}): 앱이 여러 개면 --instance로 고르고, 프로젝트는 절대 경로와 신뢰를 확인하세요",
                status.name
            ));
            return Err(status);
        }
    };
    match &reason {
        SelectReason::Validated => log.info("검증한 Stellar 앱에 붙어 attached 세션을 시작합니다"),
        SelectReason::NoApp(why) => log.info(&format!(
            "실행 중 앱이 없어 headless 읽기 세션을 시작합니다: {why}"
        )),
        SelectReason::ValidationFailed(why) => log.warn(&format!(
            "앱 endpoint 검증에 실패해 앱에 아무것도 보내지 않고 headless 읽기 세션을 시작합니다: {why}"
        )),
    }
    match selected {
        Selected::Attached((_endpoint, mut session)) => {
            let server = attached_server(&mut session, log)?;
            Ok((server, Some(session)))
        }
        Selected::Headless(backend) => Ok((server::Server::headless(backend), None)),
    }
}

#[cfg(not(target_os = "macos"))]
fn select(
    project: &std::path::Path,
    _instance: Option<&str>,
    _log: &mut Logger<io::Stderr>,
) -> Result<(server::Server, Option<()>), Exit> {
    // 실행 중 앱 연결은 macOS 전용이므로(ADR-0006) headless만 고릅니다.
    crate::headless::Headless::select(project)
        .map(|backend| (server::Server::headless(backend), None))
}

/// client 등록 정보를 한 줄로 씁니다(XIX.9.8).
fn print_connection_info(
    project: &std::path::Path,
    config: &ProtocolConfig,
    out: &mut dyn Write,
    log: &mut Logger<io::Stderr>,
) -> Exit {
    let command = match connection_info::current_command() {
        Ok(Some(command)) => command,
        Ok(None) => {
            log.error("실행 파일 경로가 UTF-8이 아니라 연결 정보를 만들 수 없습니다");
            return exit::IOERR;
        }
        Err(e) => {
            log.error(&format!("실행 파일 경로를 확인할 수 없습니다: {e}"));
            return exit::IOERR;
        }
    };
    // `.`·상대 경로·symlink를 실제 절대 경로로 정규화합니다. 신뢰 확인은 headless 시작 때 하므로 여기서는
    // 프로젝트 manifest가 있는지만 봅니다.
    let absolute = match std::fs::canonicalize(project) {
        Ok(path) => path,
        Err(e) => {
            log.error(&format!("프로젝트 경로를 확인할 수 없습니다: {e}"));
            return exit::USAGE;
        }
    };
    if !absolute.join(MANIFEST).is_file() {
        log.error(&format!(
            "{}에 {MANIFEST}가 없어 Stellar 프로젝트가 아닙니다",
            absolute.display()
        ));
        return exit::USAGE;
    }
    let Some(absolute) = absolute.to_str() else {
        log.error("프로젝트 경로가 UTF-8이 아닙니다");
        return exit::USAGE;
    };
    let mut line = json::write(&connection_info::connection_info_for_project(
        &command, config, absolute,
    ));
    line.push('\n');
    match out.write_all(line.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => exit::OK,
        Err(e) => {
            log.error(&format!("연결 정보 출력 실패: {e}"));
            exit::IOERR
        }
    }
}

/// 실행 인자(프로그램 이름 제외)로 한 bridge 세션을 실행하고 종료 상태를 반환합니다. `input`·`output`은
/// 실행 파일이 연 표준 입출력이며, `output`에는 protocol 메시지(또는 연결 정보 한 줄)만 씁니다.
pub fn run<R: BufRead, W: Write>(
    args: &[std::ffi::OsString],
    input: &mut R,
    output: &mut W,
) -> Exit {
    let mut log = Logger::new(io::stderr());
    let mode = match parse_args(args) {
        Ok(Some(mode)) => mode,
        Ok(None) => {
            let _ = io::stderr().write_all(USAGE.as_bytes());
            return exit::OK;
        }
        Err(ArgError::ConnectionInfoNeedsProject) => {
            log.error("--connection-info에는 --project <프로젝트 경로>가 필요합니다");
            return exit::USAGE;
        }
        Err(ArgError::Unknown) => {
            log.error("알 수 없는 인자입니다. `stellar-mcp --help`로 사용법을 확인하세요.");
            return exit::USAGE;
        }
    };

    // 내장 protocol version config를 먼저 검사합니다(XIX.1.5).
    let config = match ProtocolConfig::builtin() {
        Ok(config) => config,
        Err(e) => {
            log.error(&format!("protocol version config 오류: {e}"));
            return exit::CONFIG;
        }
    };

    let mut mcp_server = server::Server::new();
    let _app_session = match mode {
        Mode::ConnectionInfo(project) => {
            return print_connection_info(&project, &config, output, &mut log)
        }
        Mode::Serve => None,
        Mode::Headless(project) => {
            match crate::headless::Headless::select(&project) {
                Ok(backend) => mcp_server = server::Server::headless(backend),
                Err(status) => {
                    log.error(
                        "읽기 프로젝트를 선택할 수 없습니다: 절대 경로와 프로젝트 신뢰를 확인하세요",
                    );
                    return status;
                }
            }
            None
        }
        Mode::Attach(instance) => match attach(instance.as_deref(), &mut log) {
            Ok((server, session)) => {
                mcp_server = server;
                Some(session)
            }
            Err(status) => return status,
        },
        Mode::Select(project, instance) => match select(&project, instance.as_deref(), &mut log) {
            Ok((server, session)) => {
                mcp_server = server;
                session
            }
            Err(status) => return status,
        },
    };

    if let Err(status) = watch_parent(&mut log) {
        return status;
    }
    log.info(&format!(
        "지원 MCP protocol version: {}",
        config.supported().join(", ")
    ));
    match server::serve_with(mcp_server, input, output, &mut log) {
        Ok(()) => exit::OK,
        Err(e) => {
            log.error(&format!("입출력 오류로 종료합니다: {e}"));
            exit::IOERR
        }
    }
}
