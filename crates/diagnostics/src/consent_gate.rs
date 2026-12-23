//! 동의에 묶인 전송 대기열 (XVI.8.4·XVI.8.5, ADR-0109 결정 6·7).
//!
//! [`TelemetryGate`]는 동의 상태와 전송 대기열을 함께 둡니다. 대기열은 [`PayloadPreview`]만 받으므로, 전송자는
//! 사용자가 preview로 본 bytes를 그대로 받습니다. 넣기와 보내기는 `Granted`에서만 동작합니다.
//!
//! 네트워크 전송자는 이 저장소에 구현하지 않습니다. [`UploadTransport`] trait만 두고, 테스트는 기록용 전송자를
//! 씁니다.
//!
//! # 철회 (XVI.8.5)
//!
//! `Granted`를 떠나는 전이([`TelemetryGate::apply`]의 철회·거절)는 대기열을 모두 버립니다. 이후 넣기·보내기는 다시
//! `Grant`할 때까지 막힙니다. 로컬 store는 건드리지 않고 보존 정책([`crate::store::RetentionPolicy`])을 따릅니다.
//!
//! 영속 대기열은 진단 디렉터리의 [`OUTBOX_FILE`]입니다. [`TelemetryGate::save`]는 동의 파일을 먼저 쓰고 대기열
//! 파일을 쓰거나 지웁니다. 그 사이에 끊겨 대기열 파일이 남아도, [`TelemetryGate::open`]은 동의가 `Granted`가
//! 아니면 대기열 파일을 지우고 버립니다. `Granted`여도 저장된 payload는 scanner로 다시 검사하고, 통과하지 못한
//! 것은 버립니다.
//!
//! ```text
//! stellar.telemetry-outbox v1
//! payload bytes=<n>
//! <번들 n bytes>
//! ```

use std::collections::VecDeque;
use std::fmt;
use std::io;
use std::path::Path;

use crate::bundle::PayloadPreview;
use crate::consent::{
    read_consent, write_consent, ConsentEvent, ConsentLoad, ConsentRecord, ConsentState,
    Transition, TransitionError, CONSENT_FILE,
};
use crate::store::{read_limited, write_private_file, StoreError, MAX_DIAGNOSTIC_BYTES};

/// 대기열 상한.
pub const MAX_QUEUED_UPLOADS: usize = 16;

/// 대기열 파일 첫 줄.
pub const OUTBOX_HEADER: &str = "stellar.telemetry-outbox v1";

/// 대기열 파일 이름(진단 디렉터리 아래).
pub const OUTBOX_FILE: &str = "outbox";

/// 전송 실패. 원인 내용은 담지 않습니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransportError;

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "진단 전송에 실패했습니다")
    }
}

impl std::error::Error for TransportError {}

/// payload를 보내는 쪽. 받은 bytes를 바꾸지 않고 보내야 합니다.
pub trait UploadTransport {
    /// payload 하나를 보냅니다.
    fn send(&mut self, payload: &[u8]) -> Result<(), TransportError>;
}

/// 대기열에 넣지 못한 이유.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadBlocked {
    /// 동의하지 않았습니다(자동 전송은 `Granted`에서만).
    NoConsent(ConsentState),
    /// 대기열이 가득 찼습니다.
    QueueFull,
}

impl fmt::Display for UploadBlocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UploadBlocked::NoConsent(state) => write!(
                f,
                "텔레메트리 동의 상태가 {}라 전송할 수 없습니다",
                state.name()
            ),
            UploadBlocked::QueueFull => write!(
                f,
                "전송 대기열이 가득 찼습니다({MAX_QUEUED_UPLOADS}개 또는 {MAX_DIAGNOSTIC_BYTES} bytes)"
            ),
        }
    }
}

impl std::error::Error for UploadBlocked {}

/// [`TelemetryGate::flush`] 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FlushReport {
    /// 보낸 payload 수.
    pub sent: usize,
    /// 남은 payload 수.
    pub kept: usize,
    /// 동의가 없어 전송자를 부르지 않았는지.
    pub blocked: bool,
    /// 전송자가 실패를 돌려줬는지(실패한 payload부터 남깁니다).
    pub failed: bool,
}

/// [`TelemetryGate::apply`] 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConsentChange {
    /// 적용한 전이.
    pub transition: Transition,
    /// 버린 대기 payload 수(`Granted`를 떠날 때만 0보다 큼).
    pub discarded: usize,
}

/// [`TelemetryGate::open`] 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenedGate {
    /// 동의 상태와 대기열.
    pub gate: TelemetryGate,
    /// 동의 파일을 읽은 결과.
    pub consent_load: ConsentLoad,
    /// 동의가 `Granted`가 아니어서 버린 대기열 파일의 payload 수.
    pub discarded_without_consent: usize,
    /// 다시 검사를 통과하지 못했거나 형식이 깨져 버린 payload 수(형식이 깨진 파일은 1).
    pub discarded_invalid: usize,
}

/// 동의 상태와 전송 대기열.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TelemetryGate {
    consent: ConsentRecord,
    queue: VecDeque<PayloadPreview>,
}

impl TelemetryGate {
    /// 빈 대기열과 `consent`로 시작합니다.
    pub fn new(consent: ConsentRecord) -> TelemetryGate {
        TelemetryGate {
            consent,
            queue: VecDeque::new(),
        }
    }

    /// 동의 record.
    pub const fn consent(&self) -> ConsentRecord {
        self.consent
    }

    /// 대기 중인 payload 수.
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// 대기 중인 payload(오래된 것부터).
    pub fn pending(&self) -> impl Iterator<Item = &PayloadPreview> + '_ {
        self.queue.iter()
    }

    /// preview를 자동 전송 대기열에 넣습니다. `Granted`에서만 받습니다.
    pub fn enqueue(&mut self, preview: PayloadPreview) -> Result<(), UploadBlocked> {
        if !self.consent.state.allows_automatic_upload() {
            return Err(UploadBlocked::NoConsent(self.consent.state));
        }
        let queued_bytes: usize = self.queue.iter().map(PayloadPreview::len).sum();
        if self.queue.len() >= MAX_QUEUED_UPLOADS
            || queued_bytes + preview.len() > MAX_DIAGNOSTIC_BYTES - OUTBOX_OVERHEAD
        {
            return Err(UploadBlocked::QueueFull);
        }
        self.queue.push_back(preview);
        Ok(())
    }

    /// 동의 사건을 적용합니다. `Granted`를 떠나면 대기열을 모두 버립니다(XVI.8.5).
    pub fn apply(
        &mut self,
        event: ConsentEvent,
        at_ms: u64,
    ) -> Result<ConsentChange, TransitionError> {
        let transition = self.consent.apply(event, at_ms)?;
        let discarded = if transition.leaves_granted() {
            let n = self.queue.len();
            self.queue.clear();
            n
        } else {
            0
        };
        Ok(ConsentChange {
            transition,
            discarded,
        })
    }

    /// 진단 디렉터리에서 동의 상태와 대기열을 엽니다. 동의가 `Granted`가 아니면 남은 대기열 파일을 지웁니다.
    pub fn open(dir: &Path) -> io::Result<OpenedGate> {
        let consent_load = read_consent(&dir.join(CONSENT_FILE));
        let mut opened = OpenedGate {
            gate: TelemetryGate::new(consent_load.record()),
            consent_load,
            discarded_without_consent: 0,
            discarded_invalid: 0,
        };
        let outbox = dir.join(OUTBOX_FILE);
        let bytes = match read_limited(&outbox) {
            Ok(bytes) => Some(bytes),
            Err(StoreError::Io(io::ErrorKind::NotFound)) => None,
            Err(StoreError::Io(kind)) => return Err(io::Error::from(kind)),
            // 상한을 넘는 파일은 형식이 깨진 것으로 봅니다.
            Err(_) => Some(Vec::new()),
        };
        let Some(bytes) = bytes else {
            return Ok(opened);
        };
        let entries = parse_outbox(&bytes);
        if !opened.gate.consent.state.allows_automatic_upload() {
            opened.discarded_without_consent = entries.as_ref().map_or(1, Vec::len);
            remove_if_exists(&outbox)?;
            return Ok(opened);
        }
        match entries {
            Some(entries) => {
                for entry in entries {
                    match PayloadPreview::revalidate(entry) {
                        Ok(preview) if opened.gate.queue.len() < MAX_QUEUED_UPLOADS => {
                            opened.gate.queue.push_back(preview);
                        }
                        _ => opened.discarded_invalid += 1,
                    }
                }
            }
            None => opened.discarded_invalid = 1,
        }
        Ok(opened)
    }

    /// 동의 파일을 쓴 뒤 대기열 파일을 쓰거나(비어 있으면) 지웁니다.
    pub fn save(&self, dir: &Path) -> io::Result<()> {
        write_consent(&dir.join(CONSENT_FILE), &self.consent)?;
        let outbox = dir.join(OUTBOX_FILE);
        if self.queue.is_empty() || !self.consent.state.allows_automatic_upload() {
            return remove_if_exists(&outbox);
        }
        let mut bytes = format!("{OUTBOX_HEADER}\n").into_bytes();
        for preview in &self.queue {
            bytes.extend_from_slice(format!("payload bytes={}\n", preview.len()).as_bytes());
            bytes.extend_from_slice(preview.bytes());
        }
        write_private_file(&outbox, &bytes)
    }

    /// 대기열을 오래된 것부터 보냅니다. `Granted`가 아니면 전송자를 부르지 않습니다.
    pub fn flush(&mut self, transport: &mut dyn UploadTransport) -> FlushReport {
        if !self.consent.state.allows_automatic_upload() {
            return FlushReport {
                kept: self.queue.len(),
                blocked: true,
                ..FlushReport::default()
            };
        }
        let mut report = FlushReport::default();
        while let Some(front) = self.queue.front() {
            if transport.send(front.bytes()).is_err() {
                report.failed = true;
                break;
            }
            self.queue.pop_front();
            report.sent += 1;
        }
        report.kept = self.queue.len();
        report
    }
}

/// 대기열 파일 머리 줄과 항목 머리 줄 여유(bytes).
const OUTBOX_OVERHEAD: usize = 64 + MAX_QUEUED_UPLOADS * 32;

fn remove_if_exists(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// 대기열 파일을 항목 bytes 목록으로 나눕니다. 형식이 깨졌으면 `None`.
fn parse_outbox(bytes: &[u8]) -> Option<Vec<Vec<u8>>> {
    let header = format!("{OUTBOX_HEADER}\n");
    let mut rest = bytes.strip_prefix(header.as_bytes())?;
    let mut entries = Vec::new();
    while !rest.is_empty() {
        let newline = rest.iter().position(|b| *b == b'\n')?;
        let line = std::str::from_utf8(&rest[..newline]).ok()?;
        let len = line.strip_prefix("payload bytes=")?;
        if len.is_empty() || (len.len() > 1 && len.starts_with('0')) {
            return None;
        }
        let len: usize = len.parse().ok()?;
        let body = rest.get(newline + 1..newline + 1 + len)?;
        entries.push(body.to_vec());
        rest = &rest[newline + 1 + len..];
        if entries.len() > MAX_QUEUED_UPLOADS {
            return None;
        }
    }
    Some(entries)
}
