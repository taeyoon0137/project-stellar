//! attached backend와 세션 시작 backend 선택 (XIX.9.4, ADR-0005 §3, ADR-0139 결정 4).
//!
//! ## backend 선택
//!
//! `stellar-mcp --project <절대 경로> [--instance <id>]`는 세션 시작 때 한 번 backend를 고르고 바꾸지 않습니다
//! ([`select_with`]). 앱이 registry에 남긴 목록을 그대로 믿지 않고, 고른 endpoint에 지금 연결해 앱 측과 같은 기준으로
//! 인증·handshake합니다(XIX.1.7 `attach`).
//!
//! | 결과 | backend |
//! |---|---|
//! | 검증 성공 | attached |
//! | 앱 없음(실행 중 앱 없음, 지정 instance 없음, 앱이 응답 없이 닫음, 연결 거부) | headless 읽기 |
//! | 검증 실패(인증 실패, 다른 사용자, 안전하지 않은 registry, handshake 위반·시간 초과, 입출력 오류) | headless 읽기 |
//! | 앱이 여러 개인데 instance 미지정 | 시작하지 않음(64 `usage`) |
//! | 앱이 시작한 bridge(결합 token 있음, XIX.1.8)의 모든 실패 | 시작하지 않음(`--attach`와 같은 종료 코드) |
//!
//! headless로 갈 때는 앱에 byte를 보내지 않습니다(인증은 HELLO 전에 함). headless는 앱과 무관한 L1 읽기 능력만 내므로
//! fallback이 권한을 늘리지 않습니다.
//!
//! ## attached backend
//!
//! tool 목록은 link가 처리하는 편집 tool 세 개([`crate::attached::attached_tools`])이고 resource는 없습니다. 앱이 문서
//! 내용을 bridge로 내보내는 경로가 없으므로 내용은 `ApprovedScope`를 거치는 headless 경로로만 나갑니다(XIX.2.5). 권한
//! 상한(모드·첫 연결 승인)과 lease·승인 판정은 앱 앞단이 하고, bridge는 그 판정 결과를 그대로 tool 결과로 냅니다.

use std::fmt;

use crate::attached::{attached_tools, AttachedLink, LinkTransport};
use crate::catalog::tools::descriptor;
use crate::failure::{fail, ResultKind};
use crate::json::JsonValue;
use crate::jsonrpc::{codes, RpcError};

/// attached 세션의 MCP `instructions`(고정 안내, 프로젝트 문자열 없음).
pub const ATTACHED_INSTRUCTIONS: &str = "\
Stellar MCP attached 세션입니다. 실행 중 Stellar 앱의 창 하나에 묶여 있고, 모든 편집은 앱의 lease·사용자 승인·DocumentThread 경로로 적용됩니다.

- 순서: `document.begin_agent_edit`로 편집할 node와 작업 설명을 제출하면 사용자가 앱에서 승인할 때까지 기다린 뒤 `lease-granted` 또는 거부를 돌려줍니다. 승인되면 `document.propose_commands`로 command 묶음을 제안하고(사용자 승인 뒤 `applied`), 끝나면 `document.complete_agent_edit`로 완료합니다. 완료한 변경은 앱에서 Undo 한 번으로 되돌릴 수 있습니다.
- 결과: 성공한 tool 결과의 `structuredContent.data`는 `{\"result\": \"ok\", \"message\": <판정 code>}`입니다. 거부는 같은 판정 code를 가진 tool 실패입니다. 사용자가 응답하지 않으면 대기 요청은 거부(`approval-expired`)로 닫히므로 다시 요청합니다.
- 신뢰 경계: 앱이 돌려주는 code는 고정 문자열입니다. 프로젝트 문자열은 이 세션 결과에 들어가지 않습니다.";

/// tool 호출을 앱에 보내는 수단([`AttachedLink`]).
pub trait ToolLink: fmt::Debug + Send {
    /// tool 하나를 앱에 보냅니다. 처리하지 않는 tool이면 `None`.
    fn call_tool(&mut self, name: &str, args: &JsonValue) -> Option<Result<JsonValue, RpcError>>;
}

impl<T: LinkTransport + fmt::Debug + Send> ToolLink for AttachedLink<T> {
    fn call_tool(&mut self, name: &str, args: &JsonValue) -> Option<Result<JsonValue, RpcError>> {
        AttachedLink::call_tool(self, name, args)
    }
}

/// 실행 중 앱에 붙은 backend.
#[derive(Debug)]
pub struct AttachedBackend {
    link: Box<dyn ToolLink>,
}

fn malformed(message: &'static str) -> RpcError {
    RpcError::new(codes::INVALID_PARAMS, message)
}

impl AttachedBackend {
    /// 앱 연결 link로 backend를 만듭니다. 세션 동안 바뀌지 않습니다.
    pub fn new(link: impl ToolLink + 'static) -> AttachedBackend {
        AttachedBackend {
            link: Box::new(link),
        }
    }

    /// `tools/list`: link가 처리하는 편집 tool. params는 비어 있어야 합니다(page 없음).
    pub fn list(&self, params: Option<&JsonValue>) -> Result<JsonValue, RpcError> {
        if params.is_some_and(|p| p.as_object().is_none_or(|fields| !fields.is_empty())) {
            return Err(malformed("tools/list params는 비어 있어야 합니다"));
        }
        Ok(JsonValue::object(vec![(
            "tools",
            JsonValue::Array(attached_tools().into_iter().map(descriptor).collect()),
        )]))
    }

    /// `tools/call`: 편집 tool 하나를 앱에 보내고 앱 판정을 결과로 돌려줍니다.
    pub fn call(&mut self, params: Option<&JsonValue>) -> Result<JsonValue, RpcError> {
        let params = params
            .filter(|p| {
                p.as_object().is_some_and(|fields| {
                    fields
                        .iter()
                        .all(|(key, _)| key == "name" || key == "arguments")
                })
            })
            .ok_or_else(|| malformed("tools/call params는 name·arguments만 받습니다"))?;
        let name = params
            .get("name")
            .and_then(JsonValue::as_str)
            .filter(|name| attached_tools().iter().any(|tool| tool.name == *name))
            .ok_or_else(|| fail(ResultKind::UnknownTool, "제공하지 않는 tool입니다"))?;
        let empty = JsonValue::Object(Vec::new());
        let args = params.get("arguments").unwrap_or(&empty);
        self.link.call_tool(name, args).unwrap_or_else(|| {
            Err(fail(
                ResultKind::Internal,
                "attached 목록과 구현이 다릅니다",
            ))
        })
    }
}

/// backend 선택 이유(stderr 로그 한 줄에만 씁니다).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectReason {
    /// endpoint 실시간 검증 성공.
    Validated,
    /// 앱 없음(fallback).
    NoApp(String),
    /// endpoint 검증 실패(fallback).
    ValidationFailed(String),
}

/// 검증 실패를 선택 표의 한 행으로 나눈 값.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachRoute {
    /// 앱 없음: headless로.
    NoApp,
    /// 검증 실패: headless로.
    ValidationFailed,
    /// 시작하지 않음(종료 코드).
    Stop(crate::exit::Exit),
}

/// 고른 backend.
#[derive(Debug)]
pub enum Selected<A, H> {
    /// 검증한 앱 연결.
    Attached(A),
    /// headless 읽기 backend.
    Headless(H),
}

/// 선택 표([모듈 문서](self))대로 backend를 고릅니다. `attach`는 실시간 검증(연결·인증·handshake), `headless`는 headless
/// backend 선택입니다. `bound`면(앱이 시작한 bridge) fallback하지 않습니다. headless 선택이 실패하면 그 종료 코드입니다.
pub fn select_with<A, E, H>(
    attach: impl FnOnce() -> Result<A, E>,
    route: impl Fn(&E) -> AttachRoute,
    exit_of: impl Fn(&E) -> crate::exit::Exit,
    headless: impl FnOnce() -> Result<H, crate::exit::Exit>,
    bound: bool,
) -> Result<(Selected<A, H>, SelectReason), crate::exit::Exit>
where
    E: fmt::Display,
{
    let error = match attach() {
        Ok(app) => return Ok((Selected::Attached(app), SelectReason::Validated)),
        Err(error) => error,
    };
    if bound {
        return Err(exit_of(&error));
    }
    let reason = match route(&error) {
        AttachRoute::Stop(status) => return Err(status),
        AttachRoute::NoApp => SelectReason::NoApp(error.to_string()),
        AttachRoute::ValidationFailed => SelectReason::ValidationFailed(error.to_string()),
    };
    headless().map(|backend| (Selected::Headless(backend), reason))
}

/// `attach` 실패를 선택 표의 행으로 나눕니다(macOS, ADR-0006).
#[cfg(target_os = "macos")]
pub fn route(error: &crate::attach::AttachError) -> AttachRoute {
    use crate::attach::AttachError;
    use stellar_local_ipc::handshake::HandshakeError;
    use stellar_local_ipc::registry::SelectError;
    match error {
        AttachError::Select(SelectError::NoApp | SelectError::NotFound { .. })
        | AttachError::Handshake(HandshakeError::Closed) => AttachRoute::NoApp,
        AttachError::Handshake(HandshakeError::Io {
            kind: std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound,
        }) => AttachRoute::NoApp,
        AttachError::Select(SelectError::Ambiguous { .. }) => AttachRoute::Stop(crate::exit::USAGE),
        // 결합 token 형식 오류는 앱이 시작한 bridge의 설정 오류입니다(fallback하지 않음).
        AttachError::Binding(_) => AttachRoute::Stop(crate::exit::CONFIG),
        _ => AttachRoute::ValidationFailed,
    }
}

#[cfg(test)]
#[path = "attached_backend_tests.rs"]
mod backend_tests;

// backend 선택 matrix(실제 앱 endpoint, 임시 registry 디렉터리를 씀).
#[cfg(test)]
mod tests {
    #[cfg(target_os = "macos")]
    mod matrix {
        use super::super::*;
        use crate::attach::attach_with;
        use std::os::unix::fs::PermissionsExt;
        use std::path::PathBuf;
        use std::time::Duration;
        use stellar_local_ipc::auth::PeerPolicy;
        use stellar_local_ipc::code_identity::CodeRule;
        use stellar_local_ipc::listener::{AppEndpoint, AppListener, ListenerEvent};
        use stellar_local_ipc::nonce::NonceLedger;
        use stellar_local_ipc::os;
        use stellar_local_ipc::registry::{InstanceId, Registry};

        struct TempDir(PathBuf);

        impl TempDir {
            fn new(tag: &str) -> TempDir {
                let path =
                    std::env::temp_dir().join(format!("smcp-sel-{tag}-{}", std::process::id()));
                let _ = std::fs::remove_dir_all(&path);
                std::fs::create_dir_all(&path).unwrap();
                TempDir(path)
            }
        }

        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::set_permissions(
                    self.0.join("r"),
                    std::fs::Permissions::from_mode(0o700),
                );
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        fn registry(tmp: &TempDir) -> Registry {
            Registry::at(tmp.0.join("r"), os::current_uid())
        }

        fn id(n: u8) -> InstanceId {
            InstanceId::from_bytes([n; 8])
        }

        /// 선택 표 한 번. headless 선택은 표식 문자열로 대신합니다.
        fn choose(
            registry: &Registry,
            policy: &PeerPolicy,
            instance: Option<&InstanceId>,
            bound: bool,
        ) -> Result<(&'static str, SelectReason), crate::exit::Exit> {
            let mut ledger = NonceLedger::new();
            select_with(
                || attach_with(registry, policy, instance, &mut ledger),
                route,
                crate::attach::AttachError::exit,
                || Ok("headless"),
                bound,
            )
            .map(|(selected, reason)| {
                (
                    match selected {
                        Selected::Attached(_) => "attached",
                        Selected::Headless(marker) => marker,
                    },
                    reason,
                )
            })
        }

        #[test]
        fn backend_selection_matrix_follows_live_endpoint_validation() {
            // 검증 기준(XIX.9.4): backend 선택 matrix(앱 없음, 검증 실패, 검증 성공).
            let tmp = TempDir::new("matrix");
            let reg = registry(&tmp);
            let policy = PeerPolicy::for_current_process().unwrap();

            // 1. 앱 없음 → headless.
            let (chosen, reason) = choose(&reg, &policy, None, false).unwrap();
            assert_eq!(chosen, "headless");
            assert!(matches!(reason, SelectReason::NoApp(_)), "{reason:?}");

            // 2. 검증 실패(앱이 bridge 기준을 만족하지 않음) → headless, 앱이 받은 handshake 0.
            let endpoint = AppEndpoint::bind(&reg, id(7)).unwrap();
            let app = AppListener::spawn(endpoint, policy.clone()).unwrap();
            let strict =
                PeerPolicy::new(os::current_uid(), CodeRule::Custom("anchor apple".into()))
                    .unwrap();
            let (chosen, reason) = choose(&reg, &strict, None, false).unwrap();
            assert_eq!(chosen, "headless");
            assert!(
                matches!(reason, SelectReason::ValidationFailed(_)),
                "{reason:?}"
            );
            if let Ok(event) = app.events().recv_timeout(Duration::from_millis(300)) {
                panic!("검증 실패 endpoint에 보낸 것 0이어야 함: {event:?}");
            }

            // 3. 검증 성공 → attached.
            let (chosen, reason) = choose(&reg, &policy, None, false).unwrap();
            assert_eq!(chosen, "attached");
            assert_eq!(reason, SelectReason::Validated);
            assert!(matches!(
                app.events().recv_timeout(Duration::from_secs(10)).unwrap(),
                ListenerEvent::Connected { .. }
            ));

            // 앱이 시작한 bridge(결합 token)는 fallback하지 않고 실패 종료입니다.
            assert_eq!(
                choose(&reg, &strict, None, true).unwrap_err(),
                crate::exit::NOPERM
            );
        }

        #[test]
        fn ambiguous_apps_are_not_chosen_arbitrarily() {
            let tmp = TempDir::new("ambiguous");
            let reg = registry(&tmp);
            let policy = PeerPolicy::for_current_process().unwrap();
            let _a = AppListener::spawn(AppEndpoint::bind(&reg, id(1)).unwrap(), policy.clone())
                .unwrap();
            let _b = AppListener::spawn(AppEndpoint::bind(&reg, id(2)).unwrap(), policy.clone())
                .unwrap();
            assert_eq!(
                choose(&reg, &policy, None, false).unwrap_err(),
                crate::exit::USAGE
            );
            let (chosen, _) = choose(&reg, &policy, Some(&id(2)), false).unwrap();
            assert_eq!(chosen, "attached");
        }
    }
}
