//! attached backend의 앱 연결: 편집 tool 호출을 bridge→app frame으로 보내고 응답 frame을 받습니다 (XIX.9.4, XXIX.3.4,
//! ADR-0124 결정 3, ADR-0132 결정 3, ADR-0139 결정 4).
//!
//! handshake(XIX.1.3)를 마친 앱 연결에서 [`AttachedLink`]가 요청 frame(`stellar_local_ipc::frame`)을 쓰고 같은 요청 id의
//! `Reply` frame 하나를 기다립니다. 연결 하나에 처리 중 요청은 하나입니다(ADR-0085 `MAX_IN_FLIGHT` 1).
//!
//! - **값 변환**: tool 인자 해석은 기존 함수 하나씩입니다. `document.begin_agent_edit`은 [`parse_begin_agent_edit`],
//!   `document.propose_commands`는 [`parse_transaction`](`stellar apply`와 같은 `command_input`)입니다. command는
//!   `decode_commands`로 닫힌 enum을 만든 뒤 commands codec의 canonical bytes(`encode_command`)와 종류 이름으로 싣고,
//!   앱은 같은 codec으로 다시 읽습니다. 기준 revision은 `ProjectRevision`의 표기, 전역 resource는 `ExternalKind::name`입니다.
//!   `document.complete_agent_edit`([`COMPLETE_AGENT_EDIT`])은 인자가 없습니다.
//! - **앱이 정하는 것**: lease id·transaction id·완료 항목 id와 lease·승인·첫 연결 승인 판정은 앱이 합니다. bridge는 결과
//!   종류 이름과 판정 code만 받습니다(문서 내용 없음, ADR-0139 결정 5).
//! - **fail closed**: 응답 id가 다르거나, 응답이 아닌 frame이거나, 모르는 결과 종류 이름이거나, 응답 대기 상한
//!   (`CALL_DEADLINE`)을 넘으면 연결을 더 쓰지 않습니다([`LinkError`]). frame 상한(1 MiB)을 넘는 제안은 보내지 않고
//!   `too-large`입니다.
//! - **연결 감시**(XIX.1.4): 제품 bridge는 [`AttachedLink::watched`]로 앱 연결을 읽는 스레드 하나를 둡니다. 그 스레드가 응답
//!   frame을 넘기고, 앱이 연결을 닫거나 응답이 아닌 frame을 보내면 `on_end`를 한 번 불러 MCP 세션을 끝냅니다.

use std::fmt;
use std::io::{Read, Write};
use std::time::Duration;

use stellar_local_ipc::frame::{read_frame, write_frame, Frame, FrameError};
use stellar_ops::apply::{decode_commands, ApplyRequest, MAX_COMMANDS};
use stellar_ops::commands::codec::encode_command;

use crate::agent_protocol::catalog::resources::Availability;
use crate::agent_protocol::catalog::tools::ToolDef;
use crate::agent_protocol::permission::Permission;
use crate::failure::{fail_text, ResultKind};
use crate::json::JsonValue;
use crate::jsonrpc::RpcError;
use crate::lease::{parse_begin_agent_edit, BeginAgentEdit, BEGIN_AGENT_EDIT};
use crate::proposal::parse_transaction;
use crate::result::tool_success;

/// `document.propose_commands` tool 이름(attached catalog).
pub const PROPOSE_COMMANDS: &str = stellar_agent_protocol::catalog::tools::PROPOSE_COMMANDS.name;

/// `document.complete_agent_edit` tool 정의(attached 전용, ADR-0139 결정 4). 진행 중 편집을 정상 완료(CompleteAgentEdit)해
/// 적용한 batch를 history 항목 하나로 확정하고 lease를 풉니다. 문서를 바꾸지 않으므로 Propose 권한입니다.
pub const COMPLETE_AGENT_EDIT: ToolDef = ToolDef {
    name: "document.complete_agent_edit",
    title: "Complete agent edit",
    description: "진행 중인 에이전트 편집을 완료해 적용한 변경을 Undo 항목 하나로 확정하고 편집 lease를 풉니다",
    input_schema: r#"{"type":"object","additionalProperties":false,"properties":{}}"#,
    read_only: false,
    destructive: false,
    idempotent: false,
    availability: Availability::AttachedOnly,
    grant: Permission::Propose,
};

/// attached backend가 내놓는 tool(link가 처리하는 편집 tool, 고정 순서).
pub fn attached_tools() -> [&'static ToolDef; 3] {
    [
        &BEGIN_AGENT_EDIT,
        &stellar_agent_protocol::catalog::tools::PROPOSE_COMMANDS,
        &COMPLETE_AGENT_EDIT,
    ]
}

/// 앱 응답.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkReply {
    /// 결과 종류(ADR-0085).
    pub kind: ResultKind,
    /// 앱이 만든 고정 문장(`lease-requested`, `connection-not-approved` 등).
    pub message: String,
}

/// 앱 연결 실패. 이 뒤로는 연결을 쓰지 않습니다(fail closed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkError {
    /// frame 쓰기·읽기 실패(연결 끝 포함).
    Frame(FrameError),
    /// 응답 id가 요청 id와 다릅니다.
    Mismatch {
        /// 보낸 요청 id.
        expected: u64,
        /// 받은 응답 id.
        found: u64,
    },
    /// 응답이 아닌 frame을 받았습니다.
    NotReply,
    /// 모르는 결과 종류 이름.
    UnknownResult(String),
    /// 연결이 이미 실패했습니다.
    Broken,
    /// 응답 대기 상한을 넘었습니다(늦은 응답이 다음 요청과 섞이지 않게 연결을 더 쓰지 않음).
    TimedOut,
}

impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LinkError::Frame(e) => write!(f, "앱 연결 frame 오류: {e}"),
            LinkError::Mismatch { expected, found } => {
                write!(f, "요청 {expected}의 응답 대신 {found}를 받았습니다")
            }
            LinkError::NotReply => f.write_str("앱이 응답이 아닌 frame을 보냈습니다"),
            LinkError::UnknownResult(_) => f.write_str("앱이 모르는 결과 종류를 보냈습니다"),
            LinkError::Broken => f.write_str("앱 연결이 이미 실패했습니다"),
            LinkError::TimedOut => f.write_str("앱 응답 대기 상한을 넘었습니다"),
        }
    }
}

impl std::error::Error for LinkError {}

/// `document.begin_agent_edit` 요청 frame.
pub fn begin_frame(request: u64, begin: &BeginAgentEdit) -> Frame {
    Frame::BeginEdit {
        request,
        document: begin.document,
        targets: begin.targets.clone(),
        externals: begin
            .externals
            .iter()
            .map(|resource| (resource.kind.name().to_string(), resource.id))
            .collect(),
        description: begin.description.clone(),
    }
}

/// `document.propose_commands` 요청 frame. command를 닫힌 enum으로 바꿀 수 없으면 `invalid-proposal` 실패입니다.
pub fn propose_frame(request: u64, apply: &ApplyRequest) -> Result<Frame, RpcError> {
    let commands = decode_commands(&apply.commands)
        .map_err(|e| fail_text(ResultKind::InvalidArguments, e.to_string()))?;
    Ok(Frame::Propose {
        request,
        base_revision: apply.base_revision.to_string(),
        document: apply.document,
        commands: commands
            .iter()
            .map(|command| (command.kind().name().to_string(), encode_command(command)))
            .collect(),
    })
}

/// link가 frame을 주고받는 수단.
pub trait LinkTransport {
    /// 요청 frame 하나를 씁니다.
    fn send(&mut self, frame: &Frame) -> Result<(), LinkError>;
    /// 다음 frame 하나를 읽습니다.
    fn recv(&mut self) -> Result<Frame, LinkError>;
}

/// stream 하나로 직접 읽고 쓰는 transport(test·단순 연결).
#[derive(Debug)]
pub struct StreamTransport<S>(S);

impl<S: Read + Write> LinkTransport for StreamTransport<S> {
    fn send(&mut self, frame: &Frame) -> Result<(), LinkError> {
        write_frame(&mut self.0, frame).map_err(LinkError::Frame)
    }

    fn recv(&mut self) -> Result<Frame, LinkError> {
        read_frame(&mut self.0).map_err(LinkError::Frame)
    }
}

/// 연결 감시 스레드가 읽은 frame을 받는 transport([`AttachedLink::watched`]).
#[derive(Debug)]
pub struct WatchedTransport {
    writer: std::os::unix::net::UnixStream,
    frames: std::sync::mpsc::Receiver<Frame>,
    deadline: Duration,
}

impl LinkTransport for WatchedTransport {
    fn send(&mut self, frame: &Frame) -> Result<(), LinkError> {
        write_frame(&mut self.writer, frame).map_err(LinkError::Frame)
    }

    fn recv(&mut self) -> Result<Frame, LinkError> {
        use std::sync::mpsc::RecvTimeoutError;
        self.frames
            .recv_timeout(self.deadline)
            .map_err(|error| match error {
                RecvTimeoutError::Timeout => LinkError::TimedOut,
                RecvTimeoutError::Disconnected => LinkError::Frame(FrameError::Closed),
            })
    }
}

/// 앱 연결이 끝난 이유(연결 감시, XIX.1.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkEnd {
    /// 앱이 연결을 닫았습니다.
    Closed,
    /// 응답이 아니거나 형식이 틀린 frame을 받았습니다.
    UnexpectedData,
    /// 읽기 오류.
    ReadError(std::io::ErrorKind),
}

impl LinkEnd {
    fn of(error: &FrameError) -> LinkEnd {
        match error {
            FrameError::Closed => LinkEnd::Closed,
            FrameError::Io(kind) => LinkEnd::ReadError(*kind),
            _ => LinkEnd::UnexpectedData,
        }
    }

    /// XXIV.1.2 표에 따른 종료 상태(handshake 뒤 연결 감시와 같은 값: 닫힘 69, 정의되지 않은 data 76, 읽기 오류 74).
    pub fn exit(self) -> crate::exit::Exit {
        match self {
            LinkEnd::Closed => crate::exit::UNAVAILABLE,
            LinkEnd::UnexpectedData => crate::exit::PROTOCOL,
            LinkEnd::ReadError(_) => crate::exit::IOERR,
        }
    }
}

impl fmt::Display for LinkEnd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LinkEnd::Closed => f.write_str("Stellar 앱이 연결을 닫았습니다"),
            LinkEnd::UnexpectedData => {
                f.write_str("Stellar 앱이 정의되지 않은 IPC 메시지를 보냈습니다")
            }
            LinkEnd::ReadError(kind) => write!(f, "Stellar 앱 연결 읽기 오류: {kind:?}"),
        }
    }
}

/// 앱 연결 하나(handshake 뒤 stream).
#[derive(Debug)]
pub struct AttachedLink<T> {
    transport: T,
    next: u64,
    broken: bool,
}

impl<S: Read + Write> AttachedLink<StreamTransport<S>> {
    /// handshake를 마친 stream으로 link를 만듭니다. 요청 id는 1부터 셉니다.
    pub fn new(stream: S) -> AttachedLink<StreamTransport<S>> {
        AttachedLink::with_transport(StreamTransport(stream))
    }
}

impl AttachedLink<WatchedTransport> {
    /// 연결 감시 스레드를 두는 제품 link를 만듭니다. 스레드가 `stream`의 복제본에서 frame을 읽어 응답은 link에 넘기고,
    /// 앱이 연결을 닫거나 응답이 아닌 frame을 보내면 `on_end`를 한 번 부릅니다(XIX.1.4). 응답 대기 상한은 `deadline`입니다.
    pub fn watched<F>(
        stream: std::os::unix::net::UnixStream,
        deadline: Duration,
        on_end: F,
    ) -> std::io::Result<AttachedLink<WatchedTransport>>
    where
        F: FnOnce(LinkEnd) + Send + 'static,
    {
        let mut reader = stream.try_clone()?;
        reader.set_read_timeout(None)?;
        let (sender, frames) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("stellar-mcp-app-link".into())
            .spawn(move || {
                let end = loop {
                    match read_frame(&mut reader) {
                        Ok(frame @ Frame::Reply { .. }) => {
                            if sender.send(frame).is_err() {
                                return;
                            }
                        }
                        Ok(_) => break LinkEnd::UnexpectedData,
                        Err(error) => break LinkEnd::of(&error),
                    }
                };
                drop(sender);
                on_end(end);
            })?;
        Ok(AttachedLink::with_transport(WatchedTransport {
            writer: stream,
            frames,
            deadline,
        }))
    }
}

impl<T: LinkTransport> AttachedLink<T> {
    /// transport로 link를 만듭니다. 요청 id는 1부터 셉니다.
    pub fn with_transport(transport: T) -> AttachedLink<T> {
        AttachedLink {
            transport,
            next: 1,
            broken: false,
        }
    }

    /// 요청 frame 하나를 보내고 응답을 기다립니다. `frame`의 요청 id는 이 함수가 정합니다.
    fn call(&mut self, make: impl FnOnce(u64) -> Frame) -> Result<LinkReply, LinkError> {
        if self.broken {
            return Err(LinkError::Broken);
        }
        let request = self.next;
        self.next += 1;
        let outcome = self.exchange(make(request), request);
        if outcome.is_err() {
            self.broken = true;
        }
        outcome
    }

    fn exchange(&mut self, frame: Frame, request: u64) -> Result<LinkReply, LinkError> {
        self.transport.send(&frame)?;
        match self.transport.recv()? {
            Frame::Reply {
                request: found,
                result,
                message,
            } => {
                if found != request {
                    return Err(LinkError::Mismatch {
                        expected: request,
                        found,
                    });
                }
                let kind =
                    ResultKind::from_name(&result).ok_or(LinkError::UnknownResult(result))?;
                Ok(LinkReply { kind, message })
            }
            _ => Err(LinkError::NotReply),
        }
    }

    /// 대상 선언·lease 요청.
    pub fn begin_edit(&mut self, begin: &BeginAgentEdit) -> Result<LinkReply, LinkError> {
        self.call(|request| begin_frame(request, begin))
    }

    /// command 제안(사용자 승인 대기). 바깥 `Err`는 보내기 전 입력 실패(닫힌 enum으로 바꿀 수 없음, frame 상한 초과)이고
    /// 연결은 그대로 씁니다. 안쪽 `Err`는 연결 실패입니다.
    pub fn propose(
        &mut self,
        apply: &ApplyRequest,
    ) -> Result<Result<LinkReply, LinkError>, RpcError> {
        let frame = propose_frame(0, apply)?;
        if let Err(error) = stellar_local_ipc::frame::encode(&frame) {
            return Err(fail_text(frame_kind(&error), error.to_string()));
        }
        Ok(self.call(|id| with_request(frame, id)))
    }

    /// 정상 완료(CompleteAgentEdit).
    pub fn complete(&mut self) -> Result<LinkReply, LinkError> {
        self.call(|request| Frame::Complete { request })
    }

    /// 연결이 실패해 더 쓰지 않는지.
    pub fn is_broken(&self) -> bool {
        self.broken
    }

    /// attached 편집 tool 호출 하나를 앱에 보내고 MCP tool 결과를 만듭니다. 앱이 성공을 돌려주면
    /// `{"result": <종류 이름>, "message": <고정 문장>}` 성공 결과, 거부하면 그 결과 종류의 실패입니다. 이 link가
    /// 다루지 않는 tool이면 `None`입니다.
    pub fn call_tool(
        &mut self,
        name: &str,
        args: &JsonValue,
    ) -> Option<Result<JsonValue, RpcError>> {
        let outcome = if name == BEGIN_AGENT_EDIT.name {
            parse_begin_agent_edit(args)
                .map_err(|e| fail_text(e.kind, e.message))
                .and_then(|begin| self.begin_edit(&begin).map_err(link_failure))
        } else if name == PROPOSE_COMMANDS {
            parse_transaction(args, MAX_COMMANDS)
                .map_err(|e| fail_text(ResultKind::InvalidArguments, e.message))
                .and_then(|apply| self.propose(&apply)?.map_err(link_failure))
        } else if name == COMPLETE_AGENT_EDIT.name {
            match args.as_object() {
                Some([]) => self.complete().map_err(link_failure),
                _ => Err(fail_text(
                    ResultKind::InvalidArguments,
                    "document.complete_agent_edit에는 인자가 없습니다",
                )),
            }
        } else {
            return None;
        };
        Some(outcome.and_then(reply_result))
    }
}

fn with_request(frame: Frame, id: u64) -> Frame {
    match frame {
        Frame::Propose {
            base_revision,
            document,
            commands,
            ..
        } => Frame::Propose {
            request: id,
            base_revision,
            document,
            commands,
        },
        other => other,
    }
}

fn frame_kind(error: &FrameError) -> ResultKind {
    match error {
        FrameError::TooLarge(_) => ResultKind::TooLarge,
        _ => ResultKind::InvalidArguments,
    }
}

fn link_failure(error: LinkError) -> RpcError {
    let kind = match error {
        LinkError::TimedOut => ResultKind::Timeout,
        _ => ResultKind::Unavailable,
    };
    fail_text(kind, error.to_string())
}

fn reply_result(reply: LinkReply) -> Result<JsonValue, RpcError> {
    if reply.kind == ResultKind::Ok {
        Ok(tool_success(JsonValue::object(vec![
            ("result", JsonValue::string(reply.kind.name())),
            ("message", JsonValue::string(reply.message)),
        ])))
    } else {
        Err(fail_text(reply.kind, reply.message))
    }
}

#[cfg(test)]
#[path = "attached_tests.rs"]
mod tests;
