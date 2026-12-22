//! 외부 process 플러그인 IPC와 수명 (XXI.5.1·XXI.5.2, ADR-0097 결정 11).
//!
//! 장기 실행·native 플러그인은 앱 process에 적재(dlopen)하지 않고 별도 process로 띄웁니다. 실행 파일은 호출자가
//! 검증한 package 안 파일([`crate::package::PluginPackage::resolve`])로 정합니다.
//!
//! ## IPC 계약
//!
//! - 전송: child의 stdin·stdout, UTF-8 줄 하나가 메시지 하나입니다(JSON writer가 개행을 escape하므로 줄바꿈 없음).
//!   한 줄은 [`ProcessConfig::max_line_bytes`] 이하입니다. stderr는 Host가 읽지 않고 버립니다.
//! - 플러그인 → Host 요청: [`crate::session`]의 RPC envelope 그대로입니다. 같은 [`HostSession`](권한·상한)을 지납니다.
//!   Host는 응답(조각 포함)을 같은 줄 형식으로 stdin에 씁니다.
//! - 수명: Host가 `{"stellar_process":1,"type":"heartbeat","seq":n}`을 보내면 플러그인은
//!   `{"stellar_process":1,"type":"heartbeat-ack","seq":n}`으로 답합니다.
//! - 다음이면 Host가 process를 끝내고(kill) session을 닫습니다: heartbeat 응답이 [`ProcessConfig::heartbeat_timeout`] 안에
//!   없음, JSON이 아니거나 너무 긴 줄(protocol 위반), 권한 철회([`ProcessPlugin::revoke`]), Host 쪽 종료(drop).
//!   process가 스스로 끝나거나 죽어도 Host process에는 영향이 없고 session만 닫힙니다. Host가 끝낸 경우에는 queue에
//!   남은 요청을 실행하지 않습니다([`HostSession::abort`]).
//!
//! One thread manages the lifetime by calling [`ProcessPlugin::pump`] (the app's plugin supervisor thread). Writing stdin
//! and reading stdout each have their own thread and queue at most [`MAX_QUEUED_LINES`] lines. A child that does not read
//! stdin therefore cannot block the pump and ends on the heartbeat timeout. While its replies are backed up, no new request
//! is admitted, and a child that floods stdout waits on its own pipe.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::time::{Duration, Instant};

use crate::json::{parse, write, JsonLimits, JsonNumber, JsonValue as J};
use crate::session::HostSession;

/// 수명 메시지 version.
pub const STELLAR_PROCESS_VERSION: i64 = 1;

/// Maximum number of lines queued between the pump and each of the stdin and stdout threads.
const MAX_QUEUED_LINES: usize = 64;

/// 수명 설정.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessConfig {
    /// heartbeat 간격.
    pub heartbeat_interval: Duration,
    /// heartbeat 응답 제한 시간.
    pub heartbeat_timeout: Duration,
    /// 줄 최대 byte 수.
    pub max_line_bytes: usize,
}

impl Default for ProcessConfig {
    fn default() -> Self {
        ProcessConfig {
            heartbeat_interval: Duration::from_secs(5),
            heartbeat_timeout: Duration::from_secs(10),
            max_line_bytes: crate::rpc::MAX_MESSAGE_BYTES,
        }
    }
}

/// 강제 종료 이유.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KillReason {
    /// heartbeat 응답 없음(멈춤).
    HeartbeatTimeout,
    /// protocol 위반(JSON 아님, 너무 긴 줄, 모르는 수명 메시지).
    ProtocolViolation,
    /// 권한 철회.
    Revoked,
    /// Host 쪽 종료.
    Closed,
}

/// process 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessState {
    /// 실행 중.
    Running,
    /// 스스로 끝남(종료 code, signal이면 `None`).
    Exited(Option<i32>),
    /// Host가 끝냄.
    Killed(KillReason),
}

enum Line {
    Text(String),
    TooLong,
    Eof,
}

/// 한 외부 process 플러그인.
pub struct ProcessPlugin {
    child: Child,
    /// Lines for the stdin writer thread. Dropping it ends the thread and closes stdin.
    stdin: Option<SyncSender<String>>,
    /// The line that did not fit in the full queue and when that happened. Cleared once the line is accepted.
    unsent: Option<(String, Instant)>,
    /// One RPC message read while replies were backed up. While it is held, stdout is not read either, so a child that keeps
    /// sending requests without reading replies cannot grow the reply queue.
    deferred: Option<String>,
    lines: Receiver<Line>,
    session: Option<HostSession>,
    config: ProcessConfig,
    state: ProcessState,
    next_seq: u64,
    pending: Option<(u64, Instant)>,
    last_heartbeat: Instant,
}

impl std::fmt::Debug for ProcessPlugin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProcessPlugin")
            .field("pid", &self.child.id())
            .field("state", &self.state)
            .finish()
    }
}

fn read_lines(stdout: impl std::io::Read, max: usize, out: SyncSender<Line>) {
    let mut reader = BufReader::new(stdout);
    let mut line = Vec::new();
    loop {
        let buf = match reader.fill_buf() {
            Ok([]) | Err(_) => {
                let _ = out.send(Line::Eof);
                return;
            }
            Ok(buf) => buf,
        };
        let (taken, done) = match buf.iter().position(|b| *b == b'\n') {
            Some(i) => (i + 1, true),
            None => (buf.len(), false),
        };
        line.extend_from_slice(&buf[..if done { taken - 1 } else { taken }]);
        reader.consume(taken);
        if line.len() > max {
            let _ = out.send(Line::TooLong);
            return;
        }
        if done {
            let text = String::from_utf8(std::mem::take(&mut line)).unwrap_or_default();
            if out.send(Line::Text(text)).is_err() {
                return;
            }
        }
    }
}

impl ProcessPlugin {
    /// `command`를 별도 process로 띄웁니다. stdin·stdout은 IPC, stderr는 버립니다.
    pub fn launch(
        mut command: Command,
        session: HostSession,
        config: ProcessConfig,
    ) -> std::io::Result<ProcessPlugin> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdout = child.stdout.take().expect("piped stdout");
        let mut input = child.stdin.take().expect("piped stdin");
        let (stdin, replies) = sync_channel::<String>(MAX_QUEUED_LINES);
        std::thread::Builder::new()
            .name("stellar-plugin-process-writer".to_owned())
            .spawn(move || {
                for line in replies {
                    if writeln!(input, "{line}")
                        .and_then(|()| input.flush())
                        .is_err()
                    {
                        return;
                    }
                }
            })?;
        let (tx, lines) = sync_channel(MAX_QUEUED_LINES);
        let max = config.max_line_bytes;
        std::thread::Builder::new()
            .name("stellar-plugin-process-reader".to_owned())
            .spawn(move || read_lines(stdout, max, tx))?;
        Ok(ProcessPlugin {
            child,
            stdin: Some(stdin),
            unsent: None,
            deferred: None,
            lines,
            session: Some(session),
            config,
            state: ProcessState::Running,
            next_seq: 1,
            pending: None,
            last_heartbeat: Instant::now(),
        })
    }

    /// 현재 상태.
    pub fn state(&self) -> ProcessState {
        self.state
    }

    /// process id.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Hands one line to the writer thread. If the queue is full, keeps it in `unsent` with `since` and returns `false`.
    /// If the child closed stdin, drops the line: the pump cleans up an exited process and the heartbeat timeout a live one.
    fn send_line(&mut self, line: String, since: Instant) -> bool {
        let Some(stdin) = self.stdin.as_ref() else {
            return true;
        };
        match stdin.try_send(line) {
            Err(TrySendError::Full(line)) => {
                self.unsent = Some((line, since));
                false
            }
            Ok(()) | Err(TrySendError::Disconnected(_)) => true,
        }
    }

    /// Hands over the held line and Host replies while the queue accepts them. Returns `true` once all are handed over.
    fn send_replies(&mut self) -> bool {
        if let Some((line, since)) = self.unsent.take() {
            if !self.send_line(line, since) {
                return false;
            }
        }
        while let Some(reply) = self.session.as_ref().and_then(HostSession::try_recv) {
            if !self.send_line(reply, Instant::now()) {
                return false;
            }
        }
        true
    }

    fn finish(&mut self, state: ProcessState) -> ProcessState {
        if matches!(state, ProcessState::Killed(_)) {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
        self.stdin = None;
        if let Some(mut session) = self.session.take() {
            // Host가 끝낸 process(멈춤·위반·철회·drop)의 queue에 남은 요청은 실행하지 않습니다. 철회한 권한으로 쓰기가
            // 뒤늦게 적용되지 않게 합니다. 스스로 끝난 process는 이미 받은 요청을 끝까지 처리합니다.
            if matches!(state, ProcessState::Killed(_)) {
                session.abort();
            } else {
                session.close();
            }
        }
        self.state = state;
        state
    }

    fn exited(&mut self) -> ProcessState {
        let code = self.child.wait().ok().and_then(|s| s.code());
        self.finish(ProcessState::Exited(code))
    }

    fn handle_line(&mut self, text: &str) -> Result<(), KillReason> {
        let value = parse(
            text,
            JsonLimits {
                max_bytes: self.config.max_line_bytes,
                ..JsonLimits::default()
            },
        )
        .map_err(|_| KillReason::ProtocolViolation)?;
        if let Some(version) = value.get("stellar_process") {
            if version.as_i64() != Some(STELLAR_PROCESS_VERSION)
                || value.get("type").and_then(J::as_str) != Some("heartbeat-ack")
            {
                return Err(KillReason::ProtocolViolation);
            }
            let seq = value.get("seq").and_then(J::as_i64);
            if let Some((pending, _)) = self.pending {
                if seq == i64::try_from(pending).ok() {
                    self.pending = None;
                }
            }
            return Ok(());
        }
        if self.unsent.is_some() {
            self.deferred = Some(text.to_owned());
        } else if let Some(session) = &self.session {
            session.submit(text);
        }
        Ok(())
    }

    /// 최대 `wait` 동안 메시지를 주고받고 수명을 확인합니다. 끝난 상태면 바로 돌아옵니다.
    pub fn pump(&mut self, wait: Duration) -> ProcessState {
        if self.state != ProcessState::Running {
            return self.state;
        }
        let deadline = Instant::now() + wait;
        loop {
            // Hand Host replies to the child. If the queue is full, the heartbeat waits for room.
            let ready = self.send_replies();
            if let Ok(Some(_)) = self.child.try_wait() {
                return self.exited();
            }
            let now = Instant::now();
            // A process that leaves a heartbeat unanswered or accepts no line for that long has hung.
            let waiting = [
                self.pending.map(|(_, sent)| sent),
                self.unsent.as_ref().map(|(_, since)| *since),
            ];
            if waiting
                .into_iter()
                .flatten()
                .any(|since| now.duration_since(since) >= self.config.heartbeat_timeout)
            {
                return self.finish(ProcessState::Killed(KillReason::HeartbeatTimeout));
            }
            if ready
                && self.pending.is_none()
                && now.duration_since(self.last_heartbeat) >= self.config.heartbeat_interval
            {
                let seq = self.next_seq;
                self.next_seq += 1;
                let message = write(&J::object(vec![
                    ("stellar_process", J::int(STELLAR_PROCESS_VERSION)),
                    ("type", J::string("heartbeat")),
                    ("seq", J::Number(JsonNumber::from_u64(seq))),
                ]));
                self.pending = Some((seq, now));
                self.last_heartbeat = now;
                self.send_line(message, now);
            }
            if now >= deadline {
                return self.state;
            }
            let slice = (deadline - now).min(Duration::from_millis(10));
            if self.deferred.is_some() {
                if self.unsent.is_some() {
                    std::thread::sleep(slice);
                } else if let (Some(text), Some(session)) = (self.deferred.take(), &self.session) {
                    session.submit(&text);
                }
                continue;
            }
            match self.lines.recv_timeout(slice) {
                Ok(Line::Text(text)) => {
                    if let Err(reason) = self.handle_line(&text) {
                        return self.finish(ProcessState::Killed(reason));
                    }
                }
                Ok(Line::TooLong) => {
                    return self.finish(ProcessState::Killed(KillReason::ProtocolViolation))
                }
                Ok(Line::Eof) | Err(RecvTimeoutError::Disconnected) => {
                    // stdout이 닫혔으면 끝날 때까지 잠깐 기다립니다.
                    std::thread::sleep(Duration::from_millis(5));
                    if let Ok(Some(_)) = self.child.try_wait() {
                        return self.exited();
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// 권한 철회: process를 끝내고 session을 닫습니다.
    pub fn revoke(&mut self) -> ProcessState {
        if self.state != ProcessState::Running {
            return self.state;
        }
        self.finish(ProcessState::Killed(KillReason::Revoked))
    }
}

impl Drop for ProcessPlugin {
    fn drop(&mut self) {
        if self.state == ProcessState::Running {
            self.finish(ProcessState::Killed(KillReason::Closed));
        }
    }
}
