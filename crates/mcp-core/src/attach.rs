//! 실행 중 앱 연결과 브리지 측 인증 (XIX.1.7).
//!
//! `stellar-mcp --attach [--instance <id>]`는 MCP 세션을 시작하기 전에 registry(XIX.1.2)에서 앱을
//! 고르고, 앱 측(XIX.1.6)과 같은 기준([`PeerPolicy::for_current_process`])으로 앱을 인증한 뒤
//! handshake(XIX.1.3)합니다. 인증은 HELLO를 보내기 전에 하므로 실패하면 앱에 보낸 byte가 없습니다.
//! 실패는 XXIV.1.2 종료 코드 표([`crate::exit`])로 끝납니다([`AttachError::exit`]).
//!
//! | 실패 | 종료 코드 |
//! |---|---|
//! | 앱 인증 실패·확인 불가, 다른 사용자, 안전하지 않은 registry | 77 `noperm` |
//! | 실행 중 앱 없음, 지정 instance 없음, 앱이 응답 없이 닫음 | 69 `unavailable` |
//! | 앱이 여러 개인데 instance 미지정 | 64 `usage` |
//! | handshake 형식·nonce 위반, 앱의 REJECT | 76 `protocol` |
//! | handshake 응답 시간 초과 | 75 `tempfail` |
//! | 입출력 오류 | 74 `ioerr` |
//! | 자기 인증 기준을 만들 수 없음 | 70 `software` |
//! | socket 경로가 OS 한도 초과 | 78 `config` |
//!
//! backend 자동 선택(앱 없음이면 headless 등)은 XIX.9.4 범위이며, 이 module은 명시적 `--attach`만
//! 다룹니다.
//!
//! ## 앱이 시작한 브리지의 세션 결합 (XIX.1.8)
//!
//! 환경 변수 `STELLAR_MCP_SESSION_BINDING`(`stellar_local_ipc::binding`)이 있으면 그 token을 앱 인증을
//! 통과한 뒤 HELLO에 담아 보냅니다. 앱이 거부하면(끝난 세션·모르는 token) 77 `noperm`, 값의 형식이
//! 틀리면 연결하지 않고 78 `config`입니다. 결합은 세션 식별일 뿐 권한이 아닙니다.
//!
//! ## 한 bridge = 한 세션 (XIX.1.4)
//!
//! bridge process 하나는 MCP 연결 세션 하나만 담당하고, 그 세션은 앱 연결 하나에 묶입니다. 그래서
//! 연결은 프로세스 수명 동안 한 번만 맺고 다시 연결하지 않습니다. [`watch_app_connection`]이 앱
//! 연결을 감시하다 앱이 닫으면 MCP 세션도 끝냅니다(69 `unavailable`). bridge가 끝나면 OS가 socket을
//! 닫으므로 앱은 연결 종료 event를 한 번 기록합니다(`stellar_local_ipc::session`).

use std::fmt;
use std::io::{self, Read};

use stellar_local_ipc::auth::{AuthError, PeerPolicy};
use stellar_local_ipc::binding::{token_from_env_value, BindingToken, MalformedToken, BINDING_ENV};
use stellar_local_ipc::handshake::{connect_bound, HandshakeError, Session};
use stellar_local_ipc::nonce::NonceLedger;
use stellar_local_ipc::registry::{Endpoint, InstanceId, Registry, RegistryError, SelectError};

use crate::exit::{self, Exit};

/// 연결 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachError {
    /// registry를 읽을 수 없거나 안전하지 않습니다.
    Registry(RegistryError),
    /// 연결할 앱을 고를 수 없습니다.
    Select(SelectError),
    /// 자기 인증 기준을 만들 수 없습니다.
    Policy(AuthError),
    /// 앱 인증 또는 handshake 실패.
    Handshake(HandshakeError),
    /// 세션 결합 환경 변수 값이 형식에 맞지 않습니다(XIX.1.8, 값은 보고하지 않음).
    Binding(MalformedToken),
}

impl fmt::Display for AttachError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AttachError::Registry(e) => write!(f, "{e}"),
            AttachError::Select(e) => write!(f, "{e}"),
            AttachError::Policy(e) => write!(f, "{e}"),
            AttachError::Handshake(HandshakeError::Closed) => write!(
                f,
                "앱이 응답 없이 연결을 닫았습니다(앱이 이 브리지를 거부했거나 종료됨)"
            ),
            AttachError::Handshake(e) => write!(f, "{e}"),
            AttachError::Binding(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for AttachError {}

impl AttachError {
    /// XXIV.1.2 표에 따른 종료 상태.
    pub fn exit(&self) -> Exit {
        match self {
            AttachError::Registry(RegistryError::Insecure { .. }) => exit::NOPERM,
            AttachError::Registry(RegistryError::PathTooLong { .. }) => exit::CONFIG,
            AttachError::Registry(RegistryError::Io { .. }) => exit::IOERR,
            AttachError::Select(SelectError::Ambiguous { .. }) => exit::USAGE,
            AttachError::Select(SelectError::NoApp | SelectError::NotFound { .. }) => {
                exit::UNAVAILABLE
            }
            AttachError::Policy(_) => exit::SOFTWARE,
            AttachError::Binding(_) => exit::CONFIG,
            AttachError::Handshake(e) => match e {
                HandshakeError::Unauthenticated(_)
                | HandshakeError::PeerUserMismatch { .. }
                | HandshakeError::PeerIdentity { .. }
                | HandshakeError::BindingRejected(_) => exit::NOPERM,
                // 앱이 세션 결합 token을 거부했습니다(끝난 세션·모르는 token, XIX.1.8).
                HandshakeError::Rejected { reason } if reason == "binding-rejected" => exit::NOPERM,
                HandshakeError::Closed => exit::UNAVAILABLE,
                HandshakeError::TimedOut => exit::TEMPFAIL,
                HandshakeError::Malformed
                | HandshakeError::NonceMismatch
                | HandshakeError::NonceReused
                | HandshakeError::Rejected { .. } => exit::PROTOCOL,
                HandshakeError::Io { .. } => exit::IOERR,
            },
        }
    }
}

/// 현재 사용자 registry에서 앱을 골라 현재 프로세스 기준으로 인증·handshake합니다.
pub fn attach(
    instance: Option<&InstanceId>,
    ledger: &mut NonceLedger,
) -> Result<(Endpoint, Session), AttachError> {
    // 앱이 시작한 브리지는 세션 결합 token을 환경 변수로 받습니다(XIX.1.8). 외부 client가 띄운
    // 브리지에는 없습니다. 형식이 틀리면 연결하지 않고 끝냅니다(78 `config`).
    let value = std::env::var_os(BINDING_ENV);
    let binding = binding_from_env(value.as_deref().map(|v| v.to_string_lossy()).as_deref())?;
    let registry = Registry::for_current_user().map_err(AttachError::Registry)?;
    let policy = PeerPolicy::for_current_process().map_err(AttachError::Policy)?;
    attach_bound_with(&registry, &policy, instance, ledger, binding.as_ref())
}

/// 결합 환경 변수 값을 해석합니다.
pub fn binding_from_env(value: Option<&str>) -> Result<Option<BindingToken>, AttachError> {
    token_from_env_value(value).map_err(AttachError::Binding)
}

/// 주어진 registry·기준으로 앱을 골라 인증·handshake합니다.
pub fn attach_with(
    registry: &Registry,
    policy: &PeerPolicy,
    instance: Option<&InstanceId>,
    ledger: &mut NonceLedger,
) -> Result<(Endpoint, Session), AttachError> {
    attach_bound_with(registry, policy, instance, ledger, None)
}

/// [`attach_with`]과 같되 세션 결합 token을 함께 보냅니다(XIX.1.8, 앱 인증 뒤에만 전송).
pub fn attach_bound_with(
    registry: &Registry,
    policy: &PeerPolicy,
    instance: Option<&InstanceId>,
    ledger: &mut NonceLedger,
    binding: Option<&BindingToken>,
) -> Result<(Endpoint, Session), AttachError> {
    let report = registry.discover().map_err(AttachError::Registry)?;
    let endpoint = report
        .discovery
        .select(instance)
        .map_err(AttachError::Select)?
        .clone();
    let session =
        connect_bound(&endpoint, policy, ledger, binding).map_err(AttachError::Handshake)?;
    Ok((endpoint, session))
}

/// 앱 연결이 끝난 이유(XIX.1.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppConnectionEnd {
    /// 앱이 연결을 닫았습니다.
    Closed,
    /// handshake 뒤 정의되지 않은 data를 받았습니다.
    UnexpectedData,
    /// 읽기 오류.
    ReadError {
        /// io 오류 종류.
        kind: io::ErrorKind,
    },
}

impl AppConnectionEnd {
    /// XXIV.1.2 표에 따른 종료 상태.
    pub fn exit(self) -> Exit {
        match self {
            AppConnectionEnd::Closed => exit::UNAVAILABLE,
            AppConnectionEnd::UnexpectedData => exit::PROTOCOL,
            AppConnectionEnd::ReadError { .. } => exit::IOERR,
        }
    }
}

impl fmt::Display for AppConnectionEnd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AppConnectionEnd::Closed => write!(f, "Stellar 앱이 연결을 닫았습니다"),
            AppConnectionEnd::UnexpectedData => {
                write!(f, "Stellar 앱이 정의되지 않은 IPC 메시지를 보냈습니다")
            }
            AppConnectionEnd::ReadError { kind } => {
                write!(f, "Stellar 앱 연결 읽기 오류: {kind:?}")
            }
        }
    }
}

/// 앱 연결을 감시하는 thread를 시작합니다(XIX.1.4). 연결이 끝나면 `on_end`를 한 번 호출합니다.
///
/// handshake 뒤 bridge↔app 메시지는 아직 정의되지 않았으므로(XIX.9.4) data를 받아도 끝냅니다.
pub fn watch_app_connection<F>(session: &mut Session, on_end: F) -> io::Result<()>
where
    F: FnOnce(AppConnectionEnd) + Send + 'static,
{
    let mut reader = session.stream().try_clone()?;
    reader.set_read_timeout(None)?;
    std::thread::Builder::new()
        .name("stellar-mcp-app-watch".into())
        .spawn(move || {
            let mut buf = [0u8; 64];
            let end = loop {
                match reader.read(&mut buf) {
                    Ok(0) => break AppConnectionEnd::Closed,
                    Ok(_) => break AppConnectionEnd::UnexpectedData,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => break AppConnectionEnd::ReadError { kind: e.kind() },
                }
            };
            on_end(end);
        })?;
    Ok(())
}
