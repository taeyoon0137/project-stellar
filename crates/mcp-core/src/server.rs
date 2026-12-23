//! MCP stdio 서버 루프 (XIX.1.1).
//!
//! stdin에서 frame을 읽어 JSON-RPC로 분류하고 응답을 stdout에 씁니다. stdout에는 응답 frame만
//! 쓰고, 진행 상황·오류 로그는 [`Logger`](stderr)로만 씁니다.
//!
//! 수명주기:
//!
//! 1. `AwaitingInitialize`: `initialize` request와 `ping`만 처리합니다. 다른 request는
//!    [`codes::SERVER_NOT_INITIALIZED`]로 거부합니다.
//! 2. `Initialized`: `initialize` 응답 후. client의 `notifications/initialized`를 기다립니다.
//! 3. `Ready`: 선택된 headless backend의 resource와 검증 tool, 또는 attached backend의 편집 tool을 제공하며(ADR-0139
//!    결정 4), backend가 없는 기본 세션은 ping만 제공합니다.
//!
//! notification에는 응답하지 않습니다. client가 보낸 response는 서버가 request를 보내지 않으므로
//! 로그만 남기고 무시합니다.
//!
//! `initialize`의 `protocolVersion`은 `config/mcp-protocol.yaml`에 고정한 목록으로 협상합니다
//! (XIX.1.5, [`crate::protocol`]). MCP Lifecycle "Version Negotiation"에 따라 지원하지 않는
//! version 요청에는 오류 대신 서버 선호 version으로 응답하고, 그 version을 쓸지는 client가
//! 정합니다. `protocolVersion`이 문자열이 아니면 `-32602`로 거부하고 initialize 전 상태를
//! 유지합니다.

use std::io::{self, BufRead, Write};

use stellar_agent_protocol::instructions;
use stellar_agent_protocol::limits;

use crate::failure::{ResultKind, WithDetail};

use crate::framing::{read_frame, write_frame, Frame};
use crate::json::{self, JsonLimits, JsonValue};
use crate::jsonrpc::{classify, codes, response_err, response_ok, Incoming, RpcError};
use crate::log::Logger;
use crate::protocol::{
    truncate_for_log, Negotiation, ProtocolConfig, ProtocolConfigError, PREFERRED_VERSION,
};

/// 서버 이름(`serverInfo.name`).
pub const SERVER_NAME: &str = "stellar-mcp";
/// 선호 MCP protocol version. 코드에 값을 두지 않고 빌드 시 `config/mcp-protocol.yaml`의 첫
/// 항목에서 가져옵니다(XIX.1.5).
pub const PROTOCOL_VERSION: &str = PREFERRED_VERSION;
/// 수신·송신 메시지 최대 byte 수(XIX.9.10, `stellar_agent_protocol::limits`).
pub use stellar_agent_protocol::limits::MAX_MESSAGE_BYTES;
/// 수신 JSON 최대 중첩 깊이.
pub const MAX_MESSAGE_DEPTH: usize = 64;
/// 수신 JSON 최대 값 개수([`JsonLimits::max_nodes`]). 크기 상한 안의 작은 값 flood가 메시지 하나로
/// 수십 MiB를 쓰지 않게 합니다.
pub const MAX_MESSAGE_NODES: usize = 65_536;

/// 서버 수명주기 단계.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// `initialize` 대기.
    AwaitingInitialize,
    /// `initialize` 응답 후, `notifications/initialized` 대기.
    Initialized,
    /// 정상 운용.
    Ready,
}

/// 한 stdio 연결의 서버 상태.
#[derive(Debug)]
pub struct Server {
    phase: Phase,
    protocol: Result<ProtocolConfig, ProtocolConfigError>,
    headless: Option<crate::headless::Headless>,
    attached: Option<crate::attached_backend::AttachedBackend>,
    limiter: crate::limits::RateLimiter,
    deadline: std::time::Duration,
    max_response: usize,
}

impl Default for Server {
    fn default() -> Self {
        Server::new()
    }
}

impl Server {
    /// 내장 protocol config를 쓰는 `initialize` 대기 상태의 서버.
    ///
    /// 내장 config가 잘못되면 initialize가 `-32603`으로 실패합니다. 실행 파일은 시작 시 config를
    /// 먼저 검사해 이 경우 종료 코드 78로 끝납니다.
    pub fn new() -> Server {
        Server {
            phase: Phase::AwaitingInitialize,
            protocol: ProtocolConfig::builtin(),
            headless: None,
            attached: None,
            limiter: crate::limits::RateLimiter::default(),
            deadline: limits::CALL_DEADLINE,
            max_response: MAX_MESSAGE_BYTES,
        }
    }

    /// 주어진 protocol config를 쓰는 서버.
    pub fn with_config(config: ProtocolConfig) -> Server {
        Server {
            phase: Phase::AwaitingInitialize,
            protocol: Ok(config),
            headless: None,
            attached: None,
            limiter: crate::limits::RateLimiter::default(),
            deadline: limits::CALL_DEADLINE,
            max_response: MAX_MESSAGE_BYTES,
        }
    }

    /// 명시적으로 선택한 읽기 backend로 세션을 시작합니다. 이후 backend는 바뀌지 않습니다.
    pub fn headless(backend: crate::headless::Headless) -> Self {
        Self {
            headless: Some(backend),
            ..Self::new()
        }
    }

    /// 실행 중 앱에 붙은 attached backend로 세션을 시작합니다(XIX.9.4). 이후 backend는 바뀌지 않습니다.
    pub fn attached(backend: crate::attached_backend::AttachedBackend) -> Self {
        Self {
            attached: Some(backend),
            ..Self::new()
        }
    }

    /// 호출 대기 상한을 바꿉니다(테스트·실측 전용, 기본 [`limits::CALL_DEADLINE`]).
    #[doc(hidden)]
    pub fn with_call_deadline(mut self, deadline: std::time::Duration) -> Self {
        self.deadline = deadline;
        self
    }

    /// 응답 크기 상한을 바꿉니다(테스트 전용, 기본 [`MAX_MESSAGE_BYTES`]).
    #[doc(hidden)]
    pub fn with_response_limit(mut self, bytes: usize) -> Self {
        self.max_response = bytes.min(MAX_MESSAGE_BYTES);
        self
    }

    /// 현재 단계.
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// frame 하나를 처리하고, 보낼 응답이 있으면 반환합니다.
    pub fn handle_frame<L: Write>(
        &mut self,
        bytes: &[u8],
        log: &mut Logger<L>,
    ) -> Option<JsonValue> {
        let limits = JsonLimits {
            max_bytes: MAX_MESSAGE_BYTES,
            max_depth: MAX_MESSAGE_DEPTH,
            max_nodes: MAX_MESSAGE_NODES,
        };
        let value = match json::parse_bytes(bytes, limits) {
            Ok(value) => value,
            Err(e) => {
                log.warn(&format!("JSON 파싱 실패: {e}"));
                let error = RpcError::new(
                    codes::PARSE_ERROR,
                    format!("JSON 파싱 실패({})", e.kind.code()),
                )
                .with_data(JsonValue::object(vec![(
                    "offset",
                    JsonValue::int(i64::try_from(e.offset).unwrap_or(i64::MAX)),
                )]));
                return Some(response_err(None, &error));
            }
        };
        match classify(value) {
            Err(invalid) => {
                log.warn(&format!("잘못된 request: {}", invalid.error.message));
                Some(response_err(invalid.id.as_ref(), &invalid.error))
            }
            Ok(Incoming::Response { .. }) => {
                log.info("client response는 처리하지 않습니다(무시)");
                None
            }
            Ok(Incoming::Notification { method, .. }) => {
                self.notification(&method, log);
                None
            }
            Ok(Incoming::Request { id, method, params }) => {
                let started = std::time::Instant::now();
                let outcome = match self.limiter.admit(&method, started) {
                    Err(retry_after) => Err(crate::failure::fail(
                        ResultKind::Busy,
                        "호출량 상한을 넘었습니다. 잠시 뒤 다시 요청하세요",
                    )
                    .with_detail(
                        "retry_after_ms",
                        JsonValue::int(i64::try_from(retry_after.as_millis()).unwrap_or(i64::MAX)),
                    )),
                    Ok(()) => self.request(&method, params.as_ref(), log).and_then(|result| {
                        if started.elapsed() > self.deadline {
                            Err(crate::failure::fail(
                                ResultKind::Timeout,
                                "호출 대기 상한을 넘어 결과를 버렸습니다. 범위를 줄여 다시 요청하세요",
                            ))
                        } else {
                            Ok(result)
                        }
                    }),
                };
                let mut response = self.respond(&id, &method, outcome, log);
                if json::write(&response).len() + 1 > self.max_response {
                    let too_large = crate::failure::fail(
                        ResultKind::TooLarge,
                        "응답이 메시지 상한(1 MiB)을 넘습니다. 범위를 줄여 다시 요청하세요",
                    );
                    response = self.respond(&id, &method, Err(too_large), log);
                }
                Some(response)
            }
        }
    }

    /// 결과·실패를 응답으로 만듭니다. `tools/call`의 실행 실패(종류가 있고 protocol 오류가 아닌 실패)는
    /// `isError` 결과입니다(XIX.9.9).
    fn respond<L: Write>(
        &self,
        id: &crate::jsonrpc::RequestId,
        method: &str,
        outcome: Result<JsonValue, RpcError>,
        log: &mut Logger<L>,
    ) -> JsonValue {
        match outcome {
            Ok(result) => response_ok(id, result),
            Err(error) => {
                log.warn(&format!(
                    "request 거부({}): {}",
                    error.code,
                    truncate_for_log(method)
                ));
                match crate::failure::kind_of(&error) {
                    Some(kind) if method == "tools/call" && !kind.is_protocol_error() => {
                        response_ok(id, crate::result::tool_failure(&error))
                    }
                    _ => response_err(Some(id), &error),
                }
            }
        }
    }

    fn request<L: Write>(
        &mut self,
        method: &str,
        params: Option<&JsonValue>,
        log: &mut Logger<L>,
    ) -> Result<JsonValue, RpcError> {
        match method {
            "ping" => Ok(JsonValue::Object(Vec::new())),
            "initialize" => self.initialize(params, log),
            _ if self.phase == Phase::AwaitingInitialize => Err(RpcError::new(
                codes::SERVER_NOT_INITIALIZED,
                "initialize 전에는 ping만 허용합니다",
            )),
            "resources/list"
            | "resources/templates/list"
            | "resources/read"
            | "tools/list"
            | "tools/call"
                if self.headless.is_some() =>
            {
                if self.phase != Phase::Ready {
                    return Err(RpcError::new(
                        codes::SERVER_NOT_INITIALIZED,
                        "initialized notification이 필요합니다",
                    ));
                }
                let backend = self.headless.as_ref().expect("headless 분기");
                match method {
                    "resources/read" => backend.read(params),
                    "tools/call" => backend.call(params),
                    _ => backend.list(method, params),
                }
            }
            "tools/list" | "tools/call" if self.attached.is_some() => {
                if self.phase != Phase::Ready {
                    return Err(RpcError::new(
                        codes::SERVER_NOT_INITIALIZED,
                        "initialized notification이 필요합니다",
                    ));
                }
                let backend = self.attached.as_mut().expect("attached 분기");
                match method {
                    "tools/call" => backend.call(params),
                    _ => backend.list(params),
                }
            }
            // 오류 data의 method echo도 로그와 같은 길이 상한으로 자릅니다.
            _ => Err(
                RpcError::new(codes::METHOD_NOT_FOUND, "알 수 없는 method입니다").with_data(
                    JsonValue::object(vec![(
                        "method",
                        JsonValue::string(truncate_for_log(method)),
                    )]),
                ),
            ),
        }
    }

    fn initialize<L: Write>(
        &mut self,
        params: Option<&JsonValue>,
        log: &mut Logger<L>,
    ) -> Result<JsonValue, RpcError> {
        if self.phase != Phase::AwaitingInitialize {
            return Err(RpcError::new(
                codes::INVALID_REQUEST,
                "이미 initialize되었습니다",
            ));
        }
        let Some(params) = params.filter(|p| p.as_object().is_some()) else {
            return Err(RpcError::new(
                codes::INVALID_PARAMS,
                "initialize params는 object여야 합니다",
            ));
        };
        let Some(requested) = params.get("protocolVersion").and_then(JsonValue::as_str) else {
            return Err(RpcError::new(
                codes::INVALID_PARAMS,
                "initialize params에 protocolVersion 문자열이 필요합니다",
            ));
        };
        let config = self.protocol.as_ref().map_err(|e| {
            RpcError::new(
                codes::INTERNAL_ERROR,
                format!("protocol version config 오류: {e}"),
            )
        })?;
        let negotiation = config.negotiate(requested);
        let version = negotiation.version().to_string();
        match negotiation {
            Negotiation::Accepted(_) => {
                log.info(&format!("initialize 수락(protocol version {version})"));
            }
            Negotiation::Offered(_) => log.warn(&format!(
                "요청 protocol version {:?}을 지원하지 않아 {version}으로 응답합니다",
                truncate_for_log(requested)
            )),
        }
        if let Some(backend) = &self.headless {
            backend.check()?;
        }
        self.phase = Phase::Initialized;
        Ok(JsonValue::object(vec![
            ("protocolVersion", JsonValue::string(version)),
            (
                "capabilities",
                if self.headless.is_some() {
                    JsonValue::object(vec![
                        ("resources", JsonValue::Object(Vec::new())),
                        ("tools", JsonValue::Object(Vec::new())),
                    ])
                } else if self.attached.is_some() {
                    JsonValue::object(vec![("tools", JsonValue::Object(Vec::new()))])
                } else {
                    JsonValue::Object(Vec::new())
                },
            ),
            (
                "serverInfo",
                JsonValue::object(vec![
                    ("name", JsonValue::string(SERVER_NAME)),
                    ("version", JsonValue::string(env!("CARGO_PKG_VERSION"))),
                ]),
            ),
            // MCP Lifecycle `InitializeResult.instructions`(XIX.9.2): 고정 안내만 넣고 프로젝트 문자열은 넣지 않습니다.
            (
                "instructions",
                JsonValue::string(if self.headless.is_some() {
                    instructions::with_design_guide(instructions::HEADLESS_INSTRUCTIONS)
                } else if self.attached.is_some() {
                    let session = crate::attached_backend::ATTACHED_INSTRUCTIONS;
                    instructions::with_design_guide(session)
                } else {
                    instructions::BRIDGE_INSTRUCTIONS.to_string()
                }),
            ),
        ]))
    }

    fn notification<L: Write>(&mut self, method: &str, log: &mut Logger<L>) {
        match (method, self.phase) {
            ("notifications/initialized", Phase::Initialized) => {
                self.phase = Phase::Ready;
                log.info("client 초기화 완료");
            }
            ("notifications/initialized", _) => {
                log.warn("initialize 응답 전의 initialized notification을 무시합니다");
            }
            _ => log.info(&format!("notification 무시: {}", truncate_for_log(method))),
        }
    }
}

/// 입력 끝까지 frame을 처리합니다. 입출력 오류만 `Err`로 반환합니다.
pub fn serve<R: BufRead, W: Write, L: Write>(
    input: &mut R,
    output: &mut W,
    log: &mut Logger<L>,
) -> io::Result<()> {
    serve_with(Server::new(), input, output, log)
}

/// 시작 시 고정한 서버로 입력 끝까지 처리합니다.
pub fn serve_with<R: BufRead, W: Write, L: Write>(
    mut server: Server,
    input: &mut R,
    output: &mut W,
    log: &mut Logger<L>,
) -> io::Result<()> {
    log.info("stdio JSON-RPC 대기");
    loop {
        match read_frame(input, MAX_MESSAGE_BYTES)? {
            Frame::Eof => {
                log.info("입력 종료: 서버를 끝냅니다");
                return Ok(());
            }
            Frame::TooLarge { discarded } => {
                log.warn(&format!(
                    "최대 크기를 넘는 메시지를 버렸습니다({discarded} bytes)"
                ));
                let error = RpcError::new(
                    codes::INVALID_REQUEST,
                    format!("메시지가 최대 크기({MAX_MESSAGE_BYTES} bytes)를 넘습니다"),
                );
                write_frame(output, &response_err(None, &error))?;
            }
            Frame::Message(bytes) => {
                if bytes.iter().all(|b| matches!(b, b' ' | b'\t' | b'\r')) {
                    continue;
                }
                if let Some(response) = server.handle_frame(&bytes, log) {
                    write_frame(output, &response)?;
                }
            }
        }
    }
}
