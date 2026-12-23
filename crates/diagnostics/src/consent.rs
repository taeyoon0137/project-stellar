//! 텔레메트리 동의 상태 (XVI.8.3, ADR-0109 결정 5).
//!
//! 상태는 [`ConsentState::NotAsked`](기본), [`ConsentState::Declined`], [`ConsentState::Granted`]입니다. 자동 전송은
//! `Granted`에서만 허용합니다([`ConsentState::allows_automatic_upload`]). 전이 규칙은 [`transition`] 하나이고,
//! `consent_transitions.txt` fixture가 모든 (상태, 사건) 쌍을 고정합니다.
//!
//! 동의 상태는 운영체제 사용자 데이터의 진단 디렉터리 아래 [`CONSENT_FILE`]에 둡니다. 프로젝트 파일·Git에는 두지
//! 않습니다. 파일이 없으면 `NotAsked`이고, 손상됐거나 읽지 못하면 `NotAsked`로 읽고 그 사실을 알립니다(닫힘:
//! 동의를 추정하지 않으므로 전송하지 않음).
//!
//! ```text
//! stellar.telemetry-consent v1
//! consent state=granted changed_ms=1763856000000
//! ```

use std::fmt;
use std::io;
use std::path::Path;

use crate::store::{
    checked_text, decode_line, encode_line, read_limited, strip_final_newline, write_private_file,
    FieldSpec, FieldType, FieldValue, RecordSchema, StoreError,
};

/// 동의 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ConsentState {
    /// 아직 묻지 않음(기본).
    #[default]
    NotAsked,
    /// 거절(철회 포함).
    Declined,
    /// 동의.
    Granted,
}

impl ConsentState {
    /// 모든 상태.
    pub const ALL: [ConsentState; 3] = [
        ConsentState::NotAsked,
        ConsentState::Declined,
        ConsentState::Granted,
    ];

    /// 저장 이름 전체([`Self::ALL`] 순서).
    pub const NAMES: [&'static str; 3] = ["not_asked", "declined", "granted"];

    /// 저장 이름.
    pub const fn name(self) -> &'static str {
        match self {
            ConsentState::NotAsked => "not_asked",
            ConsentState::Declined => "declined",
            ConsentState::Granted => "granted",
        }
    }

    /// 저장 이름을 해석합니다.
    pub fn from_name(text: &str) -> Option<ConsentState> {
        ConsentState::ALL.into_iter().find(|s| s.name() == text)
    }

    /// 자동 전송을 허용하는지. `Granted`만 허용합니다.
    pub const fn allows_automatic_upload(self) -> bool {
        matches!(self, ConsentState::Granted)
    }
}

/// 사용자가 일으키는 사건.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConsentEvent {
    /// 동의.
    Grant,
    /// 거절.
    Decline,
    /// 동의 철회.
    Revoke,
}

impl ConsentEvent {
    /// 모든 사건.
    pub const ALL: [ConsentEvent; 3] = [
        ConsentEvent::Grant,
        ConsentEvent::Decline,
        ConsentEvent::Revoke,
    ];

    /// 고정 이름.
    pub const fn name(self) -> &'static str {
        match self {
            ConsentEvent::Grant => "grant",
            ConsentEvent::Decline => "decline",
            ConsentEvent::Revoke => "revoke",
        }
    }

    /// 이름을 해석합니다.
    pub fn from_name(text: &str) -> Option<ConsentEvent> {
        ConsentEvent::ALL.into_iter().find(|e| e.name() == text)
    }
}

/// 전이 오류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionError {
    /// 동의하지 않은 상태에서 철회했습니다.
    NothingToRevoke,
}

impl TransitionError {
    /// 고정 이름.
    pub const fn name(self) -> &'static str {
        match self {
            TransitionError::NothingToRevoke => "nothing_to_revoke",
        }
    }
}

impl fmt::Display for TransitionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TransitionError::NothingToRevoke => write!(f, "철회할 동의가 없습니다"),
        }
    }
}

impl std::error::Error for TransitionError {}

/// 전이 규칙(하나뿐인 경로).
pub const fn transition(
    state: ConsentState,
    event: ConsentEvent,
) -> Result<ConsentState, TransitionError> {
    match (state, event) {
        (_, ConsentEvent::Grant) => Ok(ConsentState::Granted),
        (_, ConsentEvent::Decline) => Ok(ConsentState::Declined),
        (ConsentState::Granted, ConsentEvent::Revoke) => Ok(ConsentState::Declined),
        (ConsentState::NotAsked | ConsentState::Declined, ConsentEvent::Revoke) => {
            Err(TransitionError::NothingToRevoke)
        }
    }
}

/// 적용한 전이.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transition {
    /// 이전 상태.
    pub from: ConsentState,
    /// 사건.
    pub event: ConsentEvent,
    /// 새 상태.
    pub to: ConsentState,
}

impl Transition {
    /// 상태가 바뀌었는지.
    pub fn changed(&self) -> bool {
        self.from != self.to
    }

    /// `Granted`를 떠났는지(철회·거절). 이때 전송 대기열을 버립니다(XVI.8.5).
    pub fn leaves_granted(&self) -> bool {
        self.from == ConsentState::Granted && self.to != ConsentState::Granted
    }
}

/// 동의 파일 첫 줄.
pub const CONSENT_HEADER: &str = "stellar.telemetry-consent v1";

/// 동의 파일 이름(진단 디렉터리 아래).
pub const CONSENT_FILE: &str = "consent";

/// 동의 record 줄.
pub const CONSENT_SCHEMA: RecordSchema = RecordSchema {
    tag: "consent",
    fields: &[
        FieldSpec {
            name: "state",
            ty: FieldType::Name(&ConsentState::NAMES),
        },
        FieldSpec {
            name: "changed_ms",
            ty: FieldType::U64,
        },
    ],
};

/// 저장하는 동의 상태와 마지막 변경 시각.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ConsentRecord {
    /// 상태.
    pub state: ConsentState,
    /// 마지막 변경 시각(Unix epoch ms, 한 번도 바뀌지 않았으면 0).
    pub changed_ms: u64,
}

impl ConsentRecord {
    /// 사건을 적용합니다. 상태가 바뀔 때만 시각을 갱신합니다.
    pub fn apply(
        &mut self,
        event: ConsentEvent,
        at_ms: u64,
    ) -> Result<Transition, TransitionError> {
        let to = transition(self.state, event)?;
        let applied = Transition {
            from: self.state,
            event,
            to,
        };
        if applied.changed() {
            self.state = to;
            self.changed_ms = at_ms;
        }
        Ok(applied)
    }

    /// 파일 bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        format!(
            "{CONSENT_HEADER}\n{}\n",
            encode_line(
                &CONSENT_SCHEMA,
                &[
                    FieldValue::Name(self.state.name()),
                    FieldValue::Int(self.changed_ms)
                ]
            )
        )
        .into_bytes()
    }

    /// 파일 bytes를 해석합니다.
    pub fn from_bytes(bytes: &[u8]) -> Result<ConsentRecord, StoreError> {
        let text = checked_text(bytes)?;
        let pieces: Vec<&str> = text.split('\n').collect();
        let lines = strip_final_newline(&pieces, pieces.len())?;
        let malformed = |line| {
            StoreError::Line(crate::store::LineError {
                line,
                kind: crate::store::LineErrorKind::Header,
            })
        };
        match lines {
            [header, line] if *header == CONSENT_HEADER => {
                let (_, values) = decode_line(&[&CONSENT_SCHEMA], line, 2)?;
                let state = match values[0] {
                    FieldValue::Name(name) => ConsentState::from_name(name),
                    _ => None,
                }
                .ok_or_else(|| malformed(2))?;
                let changed_ms = match values[1] {
                    FieldValue::Int(n) => n,
                    _ => 0,
                };
                Ok(ConsentRecord { state, changed_ms })
            }
            _ => Err(malformed(1)),
        }
    }
}

/// 동의 파일을 읽은 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsentLoad {
    /// 파일이 없습니다(`NotAsked`).
    Missing,
    /// 읽었습니다.
    Loaded(ConsentRecord),
    /// 손상됐거나 읽지 못했습니다(`NotAsked`로 닫힘).
    Unreadable,
}

impl ConsentLoad {
    /// 쓸 동의 record. 읽지 못했으면 기본값(`NotAsked`)입니다.
    pub fn record(self) -> ConsentRecord {
        match self {
            ConsentLoad::Loaded(record) => record,
            ConsentLoad::Missing | ConsentLoad::Unreadable => ConsentRecord::default(),
        }
    }
}

/// 동의 파일을 읽습니다.
pub fn read_consent(path: &Path) -> ConsentLoad {
    match read_limited(path) {
        Ok(bytes) => {
            ConsentRecord::from_bytes(&bytes).map_or(ConsentLoad::Unreadable, ConsentLoad::Loaded)
        }
        Err(StoreError::Io(io::ErrorKind::NotFound)) => ConsentLoad::Missing,
        Err(_) => ConsentLoad::Unreadable,
    }
}

/// 동의 파일을 소유자 전용 권한으로 원자적으로 씁니다.
pub fn write_consent(path: &Path, record: &ConsentRecord) -> io::Result<()> {
    write_private_file(path, &record.to_bytes())
}
