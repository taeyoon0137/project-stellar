//! 프리뷰 입력 기록·재생 (XXX.4.2, ADR-0141 결정 1).
//!
//! 프리뷰 입력은 입력 재생 파일(XVI.2.1)과 같은 규칙의 UTF-8 줄 단위 텍스트로 기록합니다. 문서 내용을 담지 않고, 재생할
//! 대상과 그 대상 문서의 content hash, 고정 환경, tick별 입력만 담습니다. 파일은 **프로젝트 밖 사용자 위치**에만 둡니다
//! (쓰기·읽기와 위치 검사는 `stellar_runtime::preview_recording`이 합니다. 이 module은 파일·시각에 접근하지 않습니다).
//!
//! ```text
//! stellar-preview-replay v1
//! subject view 0190f0a1-...
//! assign 0190f0a1-... 0101
//! profile ios-app
//! environment platform 08e000000102000000
//! max-dispatch-depth 16
//! subject-hash <64 hex>
//! ticks 40
//! input 1 0190f0a1-... pointer 0190f0a1-... down 1 1
//! input 3 0190f0a1-... pointer 0190f0a1-... up 1 1
//! input 5 0190f0a1-.../0190f0a1-... event activate 0190f0a1-... -
//! ```
//!
//! - `subject component <id>` 또는 `subject view <id>`: 재생 대상. View면 `assign <변수> <값>`이 View 변수 하나의 유효 값
//!   (지정 또는 default)을 변수 id 순으로 적습니다. 값은 `null`(실제 null) 또는 TypedValue canonical bytes의 소문자 hex입니다.
//! - `profile <id>`: 고정한 Target Profile id(없으면 줄 없음). Target Profile override를 넣은 Context는 재생하는 쪽이 같은
//!   profile로 다시 만듭니다.
//! - `environment <key 이름> <hex>`: 명시한 환경 값(key 번호 순). 적지 않은 key는 registry 기본값입니다.
//! - `max-dispatch-depth <n>`: 펄스 연쇄 깊이 상한(세션 설정).
//! - `subject-hash <64 hex>`: 대상 문서 입력([`subject_bytes`])의 SHA-256(호스트가 계산). 재생할 때 지금 문서의 hash와
//!   다르면 거부합니다(XVI.2.1 `fixture-hash`와 같은 역할).
//! - `ticks <n>`: 기록한 tick 수. 재생은 정확히 이만큼 나아갑니다(입력 없는 tick 포함).
//! - `input <tick> <인스턴스> <입력>`: tick(1부터, 감소 금지)과 대상 인스턴스 key(id를 `/`로 이은 chain, scene 인스턴스부터
//!   바깥 → 안쪽)와 입력입니다. 같은 tick·같은 세션 안 순서는 기록 순서입니다.
//!   - `pointer <원천> enter|leave`, `pointer <원천> down|move|up <x> <y>`, `pointer <원천> scroll <dx> <dy>`: 포인터 입력.
//!     좌표는 view px이고 입력 재생 파일과 같은 수 표기(f32를 왕복하는 가장 짧은 10진, `-0`은 `0`, CSS 수 formatter)입니다.
//!   - `event <종류 이름> <원천> <payload>`: 직접 이벤트. payload는 `-` 또는 TypedValue hex입니다.
//!   - `nested-action <nested instance node> <action>`: nested action trigger를 직접 보냅니다.
//! - `reduced-motion <tick> <인스턴스> on|off`: 세션 중 환경 key `reduced_motion` 변경(XXX.3.5). tick `t`의 변경은 tick
//!   `t`를 처리한 뒤 적용합니다(0이면 첫 tick 전). 모든 `input` 줄 뒤에 tick 순으로 옵니다. `reduced_motion` 말고는 세션 중
//!   바꿀 수 있는 환경이 없습니다(ADR-0141 결정 2).
//! - 빈 줄과 `#` 주석 줄은 무시합니다. 같은 값은 같은 텍스트로 씁니다([`PreviewRecording::to_text`]가 읽은 입력을 그대로
//!   다시 쓰지 못하면 거부합니다: 정규형이 아닌 수·대문자 id 등).
//!
//! 재생([`replay_view`], [`replay_component`])은 기록과 같은 tick 열로 세션을 돌리므로 값 trace가 byte 단위로 같습니다
//! (평가가 tick의 순수 함수, XXX.3.3).

use std::collections::BTreeMap;
use std::fmt;
use std::fmt::Write as _;

use stellar_bindings::binding::BindingSet;
use stellar_bindings::registry::{TokenRegistry, TokenScope};
use stellar_core_types::ids::StableId;
use stellar_core_types::reference::ComponentRef;
use stellar_core_types::typed_value::TypedValue;
use stellar_document::component::definition::ComponentLibrary;
use stellar_document::component::event::EventKind;
use stellar_document::component::state_machine::{SemanticActionId, Trigger};
use stellar_document::component::state_store::InstanceKey;
use stellar_document::context::set::ContextSet;
use stellar_document::css::value::format_number;
use stellar_document::model::DocumentModel;
use stellar_document::motion::MotionSet;
use stellar_document::record_codec::encode_node_record;
use stellar_document::view_variant::condition::Assignment;
use stellar_document::view_variant::variable::{VariableValue, ViewVariableId};
use stellar_expressions::ast::EnvironmentKey;
use stellar_expressions::environment::{key_by_name, key_info, EvaluationEnvironment, ALL_KEYS};

use crate::clock::Tick;
use crate::gesture::PointerInput;
use crate::presentation::{
    FixedEnvironment, PresentationError, PresentationInput, PresentationPreview, PreviewDocument,
};
use crate::session::{PreviewSession, SessionConfig, SessionError, TickInput};

/// 파일 첫 줄.
pub const RECORDING_HEADER: &str = "stellar-preview-replay v1";

/// 기록 파일 확장자(호스트가 파일 이름에 씁니다).
pub const RECORDING_EXTENSION: &str = "stellar-preview-replay";

/// 입력 줄 수 상한(오입력 방지).
pub const MAX_RECORDED_INPUTS: usize = 1_000_000;

/// tick 수 상한(120 tick/s로 약 2.3시간).
pub const MAX_RECORDED_TICKS: u64 = 1_000_000;

/// 재생 대상.
#[derive(Debug, Clone, PartialEq)]
pub enum RecordingSubject {
    /// 컴포넌트 정의 하나(Property default).
    Component(ComponentRef),
    /// View presentation 하나.
    View {
        /// View.
        view: StableId,
        /// View 변수별 유효 값(변수 id 순).
        assignment: Vec<(ViewVariableId, VariableValue)>,
    },
}

/// 기록한 입력 내용.
#[derive(Debug, Clone, PartialEq)]
pub enum RecordedKind {
    /// 이벤트 원천 node의 포인터 입력.
    Pointer {
        /// 원천.
        source: StableId,
        /// 입력.
        input: PointerInput,
    },
    /// 직접 보낸 trigger.
    Trigger {
        /// trigger.
        trigger: Trigger,
        /// payload.
        payload: Option<TypedValue>,
    },
}

/// 기록한 입력 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedInput {
    /// tick(1부터).
    pub tick: Tick,
    /// 대상 인스턴스.
    pub instance: InstanceKey,
    /// 입력.
    pub kind: RecordedKind,
}

/// 세션 중 `reduced_motion` 변경 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MotionPreferenceChange {
    /// 바꾼 시점(이 tick을 처리한 뒤, 0이면 첫 tick 전).
    pub tick: Tick,
    /// 세션 루트 인스턴스.
    pub instance: InstanceKey,
    /// 값.
    pub on: bool,
}

/// 프리뷰 기록.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewRecording {
    /// 대상.
    pub subject: RecordingSubject,
    /// Target Profile id.
    pub profile: Option<String>,
    /// 명시 환경 값(key 번호 순).
    pub environment: Vec<(EnvironmentKey, TypedValue)>,
    /// 펄스 연쇄 깊이 상한.
    pub max_dispatch_depth: u32,
    /// 대상 문서 입력의 SHA-256.
    pub subject_hash: [u8; 32],
    /// 기록한 tick 수.
    pub ticks: u64,
    /// 입력(tick 순).
    pub inputs: Vec<RecordedInput>,
    /// `reduced_motion` 변경(tick 순).
    pub motion_changes: Vec<MotionPreferenceChange>,
}

/// 기록 파일 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingError {
    /// 줄 번호(1부터, 파일 전체 오류면 0).
    pub line: usize,
    /// 이유.
    pub reason: String,
}

impl RecordingError {
    fn at(line: usize, reason: impl Into<String>) -> RecordingError {
        RecordingError {
            line,
            reason: reason.into(),
        }
    }
}

impl fmt::Display for RecordingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}행: {}", self.line, self.reason)
    }
}

impl std::error::Error for RecordingError {}

/// 재생 오류.
#[derive(Debug, Clone, PartialEq)]
pub enum ReplayError {
    /// 기록한 대상 문서와 지금 문서가 다릅니다.
    SubjectChanged {
        /// 기록 hash.
        recorded: [u8; 32],
        /// 지금 hash.
        current: [u8; 32],
    },
    /// 재생 함수와 기록 대상 종류가 다릅니다.
    WrongSubject,
    /// 기록한 환경 값이 registry에 맞지 않습니다.
    Environment,
    /// presentation을 열지 못했습니다.
    Presentation(Box<PresentationError>),
    /// 세션을 열지 못했습니다.
    Session(Box<SessionError>),
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for ReplayError {}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn unhex(line: usize, text: &str) -> Result<Vec<u8>, RecordingError> {
    if !text.len().is_multiple_of(2) || text.is_empty() {
        return Err(RecordingError::at(line, "hex 길이가 짝수가 아닙니다"));
    }
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    text.as_bytes()
        .chunks(2)
        .map(|pair| match (digit(pair[0]), digit(pair[1])) {
            (Some(h), Some(l)) => Ok(h << 4 | l),
            _ => Err(RecordingError::at(line, "소문자 hex가 아닙니다")),
        })
        .collect()
}

fn parse_id(line: usize, text: &str) -> Result<StableId, RecordingError> {
    let id: StableId = text
        .parse()
        .map_err(|_| RecordingError::at(line, format!("StableId가 아닙니다: {text}")))?;
    if id.to_string() != text {
        return Err(RecordingError::at(
            line,
            "StableId는 소문자 정규형이어야 합니다",
        ));
    }
    Ok(id)
}

fn parse_u64(line: usize, text: &str) -> Result<u64, RecordingError> {
    let value: u64 = text
        .parse()
        .map_err(|_| RecordingError::at(line, format!("정수가 아닙니다: {text}")))?;
    if value.to_string() != text {
        return Err(RecordingError::at(line, "정수 정규형이 아닙니다"));
    }
    Ok(value)
}

fn parse_coord(line: usize, text: &str) -> Result<f32, RecordingError> {
    let value: f32 = text
        .parse()
        .map_err(|_| RecordingError::at(line, format!("수가 아닙니다: {text}")))?;
    if !value.is_finite() || format_number(value) != text {
        return Err(RecordingError::at(
            line,
            format!("수 정규형이 아닙니다: {text}"),
        ));
    }
    Ok(value)
}

fn parse_value(line: usize, text: &str) -> Result<TypedValue, RecordingError> {
    let bytes = unhex(line, text)?;
    let value = TypedValue::from_bytes(&bytes)
        .map_err(|_| RecordingError::at(line, "TypedValue bytes가 아닙니다"))?;
    if value.to_bytes() != bytes {
        return Err(RecordingError::at(line, "TypedValue 정규형이 아닙니다"));
    }
    Ok(value)
}

fn event_by_name(name: &str) -> Option<EventKind> {
    (0x01..=0xFFu8)
        .filter_map(|tag| EventKind::from_tag(tag).ok())
        .find(|kind| kind.name() == name)
}

fn key_text(key: &InstanceKey) -> String {
    key.ids()
        .iter()
        .map(StableId::to_string)
        .collect::<Vec<_>>()
        .join("/")
}

fn parse_key(line: usize, text: &str) -> Result<InstanceKey, RecordingError> {
    let ids = text
        .split('/')
        .map(|part| parse_id(line, part))
        .collect::<Result<Vec<_>, _>>()?;
    if ids.is_empty() {
        return Err(RecordingError::at(line, "인스턴스가 비었습니다"));
    }
    Ok(InstanceKey::chain(ids))
}

fn pointer_text(input: &PointerInput) -> String {
    match input {
        PointerInput::Enter => "enter".to_owned(),
        PointerInput::Leave => "leave".to_owned(),
        PointerInput::Down { x, y } => format!("down {} {}", format_number(*x), format_number(*y)),
        PointerInput::Move { x, y } => format!("move {} {}", format_number(*x), format_number(*y)),
        PointerInput::Up { x, y } => format!("up {} {}", format_number(*x), format_number(*y)),
        PointerInput::Scroll { dx, dy } => {
            format!("scroll {} {}", format_number(*dx), format_number(*dy))
        }
    }
}

fn parse_pointer(line: usize, parts: &[&str]) -> Result<PointerInput, RecordingError> {
    let pair = |parts: &[&str]| -> Result<(f32, f32), RecordingError> {
        match parts {
            [x, y] => Ok((parse_coord(line, x)?, parse_coord(line, y)?)),
            _ => Err(RecordingError::at(line, "좌표 두 개가 필요합니다")),
        }
    };
    match parts {
        ["enter"] => Ok(PointerInput::Enter),
        ["leave"] => Ok(PointerInput::Leave),
        ["down", rest @ ..] => pair(rest).map(|(x, y)| PointerInput::Down { x, y }),
        ["move", rest @ ..] => pair(rest).map(|(x, y)| PointerInput::Move { x, y }),
        ["up", rest @ ..] => pair(rest).map(|(x, y)| PointerInput::Up { x, y }),
        ["scroll", rest @ ..] => pair(rest).map(|(dx, dy)| PointerInput::Scroll { dx, dy }),
        _ => Err(RecordingError::at(line, "알 수 없는 포인터 입력")),
    }
}

impl PreviewRecording {
    /// 결정적 텍스트.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "{RECORDING_HEADER}");
        match &self.subject {
            RecordingSubject::Component(component) => {
                let _ = writeln!(out, "subject component {}", component.id());
            }
            RecordingSubject::View { view, assignment } => {
                let _ = writeln!(out, "subject view {view}");
                for (variable, value) in assignment {
                    let value = match value {
                        VariableValue::Value(v) => hex(&v.to_bytes()),
                        VariableValue::ExplicitNull => "null".to_owned(),
                    };
                    let _ = writeln!(out, "assign {} {value}", variable.stable_id());
                }
            }
        }
        if let Some(profile) = &self.profile {
            let _ = writeln!(out, "profile {profile}");
        }
        for (key, value) in &self.environment {
            let name = key_info(*key).map(|info| info.name).unwrap_or("?");
            let _ = writeln!(out, "environment {name} {}", hex(&value.to_bytes()));
        }
        let _ = writeln!(out, "max-dispatch-depth {}", self.max_dispatch_depth);
        let _ = writeln!(out, "subject-hash {}", hex(&self.subject_hash));
        let _ = writeln!(out, "ticks {}", self.ticks);
        for input in &self.inputs {
            let body = match &input.kind {
                RecordedKind::Pointer { source, input } => {
                    format!("pointer {source} {}", pointer_text(input))
                }
                RecordedKind::Trigger { trigger, payload } => {
                    let payload = payload
                        .as_ref()
                        .map(|v| hex(&v.to_bytes()))
                        .unwrap_or_else(|| "-".to_owned());
                    match trigger {
                        Trigger::Event { kind, source } => {
                            format!("event {} {source} {payload}", kind.name())
                        }
                        Trigger::NestedAction { instance, action } => {
                            format!("nested-action {instance} {}", action.stable_id())
                        }
                    }
                }
            };
            let _ = writeln!(
                out,
                "input {} {} {body}",
                input.tick,
                key_text(&input.instance)
            );
        }
        for change in &self.motion_changes {
            let _ = writeln!(
                out,
                "reduced-motion {} {} {}",
                change.tick,
                key_text(&change.instance),
                if change.on { "on" } else { "off" }
            );
        }
        out
    }

    /// 텍스트를 읽습니다. 정규형이 아니면([`PreviewRecording::to_text`]로 다시 쓴 결과가 입력의 의미 줄과 다르면) 거부합니다.
    pub fn parse(text: &str) -> Result<PreviewRecording, RecordingError> {
        let mut lines = text
            .lines()
            .enumerate()
            .map(|(i, l)| (i + 1, l))
            .filter(|(_, l)| !l.is_empty() && !l.starts_with('#'));
        match lines.next() {
            Some((_, RECORDING_HEADER)) => {}
            Some((line, _)) => return Err(RecordingError::at(line, "기록 파일 첫 줄이 아닙니다")),
            None => return Err(RecordingError::at(0, "빈 파일")),
        }
        let mut subject: Option<RecordingSubject> = None;
        let mut profile = None;
        let mut environment: Vec<(EnvironmentKey, TypedValue)> = Vec::new();
        let mut max_dispatch_depth = None;
        let mut subject_hash = None;
        let mut ticks = None;
        let mut inputs: Vec<RecordedInput> = Vec::new();
        let mut motion_changes: Vec<MotionPreferenceChange> = Vec::new();
        for (line, text) in lines {
            let parts: Vec<&str> = text.split(' ').collect();
            match parts.as_slice() {
                ["subject", "component", id] if subject.is_none() => {
                    subject = Some(RecordingSubject::Component(ComponentRef::new(parse_id(
                        line, id,
                    )?)));
                }
                ["subject", "view", id] if subject.is_none() => {
                    subject = Some(RecordingSubject::View {
                        view: parse_id(line, id)?,
                        assignment: Vec::new(),
                    });
                }
                ["assign", variable, value] if profile.is_none() && environment.is_empty() => {
                    let Some(RecordingSubject::View { assignment, .. }) = subject.as_mut() else {
                        return Err(RecordingError::at(line, "assign은 View 대상 뒤에만 옵니다"));
                    };
                    let variable = ViewVariableId::new(parse_id(line, variable)?);
                    if assignment.last().is_some_and(|(prev, _)| *prev >= variable) {
                        return Err(RecordingError::at(line, "assign은 변수 id 오름차순입니다"));
                    }
                    let value = match *value {
                        "null" => VariableValue::ExplicitNull,
                        hex => VariableValue::Value(parse_value(line, hex)?),
                    };
                    assignment.push((variable, value));
                }
                ["profile", id] if subject.is_some() && profile.is_none() => {
                    if id.is_empty() {
                        return Err(RecordingError::at(line, "profile id가 비었습니다"));
                    }
                    profile = Some((*id).to_owned());
                }
                ["environment", name, value]
                    if subject.is_some() && max_dispatch_depth.is_none() =>
                {
                    let key = key_by_name(name).ok_or_else(|| {
                        RecordingError::at(line, format!("모르는 환경 key: {name}"))
                    })?;
                    if environment
                        .last()
                        .is_some_and(|(prev, _)| prev.raw() >= key.raw())
                    {
                        return Err(RecordingError::at(
                            line,
                            "environment는 key 번호 오름차순입니다",
                        ));
                    }
                    environment.push((key, parse_value(line, value)?));
                }
                ["max-dispatch-depth", n] if subject.is_some() && max_dispatch_depth.is_none() => {
                    let n = parse_u64(line, n)?;
                    max_dispatch_depth = Some(
                        u32::try_from(n)
                            .map_err(|_| RecordingError::at(line, "깊이 상한이 너무 큽니다"))?,
                    );
                }
                ["subject-hash", h] if max_dispatch_depth.is_some() && subject_hash.is_none() => {
                    let bytes = unhex(line, h)?;
                    subject_hash = Some(
                        <[u8; 32]>::try_from(bytes.as_slice())
                            .map_err(|_| RecordingError::at(line, "hash는 32 bytes입니다"))?,
                    );
                }
                ["ticks", n] if subject_hash.is_some() && ticks.is_none() => {
                    let n = parse_u64(line, n)?;
                    if n > MAX_RECORDED_TICKS {
                        return Err(RecordingError::at(line, "tick 수 상한 초과"));
                    }
                    ticks = Some(n);
                }
                ["reduced-motion", tick, key, value] if ticks.is_some() => {
                    let tick = parse_u64(line, tick)?;
                    if Some(tick) > ticks {
                        return Err(RecordingError::at(line, "tick이 기록 범위 밖입니다"));
                    }
                    if motion_changes.last().is_some_and(|prev| prev.tick > tick) {
                        return Err(RecordingError::at(line, "tick이 줄어듭니다"));
                    }
                    let on = match *value {
                        "on" => true,
                        "off" => false,
                        _ => return Err(RecordingError::at(line, "on 또는 off입니다")),
                    };
                    motion_changes.push(MotionPreferenceChange {
                        tick,
                        instance: parse_key(line, key)?,
                        on,
                    });
                }
                ["input", tick, key, rest @ ..] if ticks.is_some() && motion_changes.is_empty() => {
                    if inputs.len() >= MAX_RECORDED_INPUTS {
                        return Err(RecordingError::at(line, "입력 수 상한 초과"));
                    }
                    let tick = parse_u64(line, tick)?;
                    if tick == 0 || Some(tick) > ticks {
                        return Err(RecordingError::at(line, "tick이 기록 범위 밖입니다"));
                    }
                    if inputs.last().is_some_and(|prev| prev.tick > tick) {
                        return Err(RecordingError::at(line, "tick이 줄어듭니다"));
                    }
                    let instance = parse_key(line, key)?;
                    let kind = match rest {
                        ["pointer", source, pointer @ ..] => RecordedKind::Pointer {
                            source: parse_id(line, source)?,
                            input: parse_pointer(line, pointer)?,
                        },
                        ["event", kind, source, payload] => {
                            let kind = event_by_name(kind).ok_or_else(|| {
                                RecordingError::at(line, format!("모르는 이벤트: {kind}"))
                            })?;
                            let payload = match *payload {
                                "-" => None,
                                hex => Some(parse_value(line, hex)?),
                            };
                            RecordedKind::Trigger {
                                trigger: Trigger::Event {
                                    kind,
                                    source: parse_id(line, source)?,
                                },
                                payload,
                            }
                        }
                        ["nested-action", node, action] => RecordedKind::Trigger {
                            trigger: Trigger::NestedAction {
                                instance: parse_id(line, node)?,
                                action: SemanticActionId::new(parse_id(line, action)?),
                            },
                            payload: None,
                        },
                        _ => return Err(RecordingError::at(line, "알 수 없는 입력")),
                    };
                    inputs.push(RecordedInput {
                        tick,
                        instance,
                        kind,
                    });
                }
                _ => return Err(RecordingError::at(line, format!("알 수 없는 줄: {text}"))),
            }
        }
        let recording = PreviewRecording {
            subject: subject.ok_or_else(|| RecordingError::at(0, "subject 줄이 없습니다"))?,
            profile,
            environment,
            max_dispatch_depth: max_dispatch_depth
                .ok_or_else(|| RecordingError::at(0, "max-dispatch-depth 줄이 없습니다"))?,
            subject_hash: subject_hash
                .ok_or_else(|| RecordingError::at(0, "subject-hash 줄이 없습니다"))?,
            ticks: ticks.ok_or_else(|| RecordingError::at(0, "ticks 줄이 없습니다"))?,
            inputs,
            motion_changes,
        };
        // 표기 하나 = 값 하나: 다시 쓴 의미 줄이 입력과 같아야 합니다.
        let meaningful: Vec<&str> = text
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect();
        let rewritten = recording.to_text();
        if rewritten.lines().collect::<Vec<_>>() != meaningful {
            return Err(RecordingError::at(0, "정규형이 아닌 기록입니다"));
        }
        Ok(recording)
    }

    /// 기록한 고정 환경(profile·환경 값). Target Profile override를 넣은 Context는 호출자가 `context`로 넘깁니다.
    pub fn fixed_environment(
        &self,
        context: Option<ContextSet>,
    ) -> Result<FixedEnvironment, ReplayError> {
        let environment = EvaluationEnvironment::from_values(self.environment.iter().cloned())
            .map_err(|_| ReplayError::Environment)?;
        Ok(FixedEnvironment {
            profile: self.profile.clone(),
            environment,
            context,
        })
    }

    /// 기록한 세션 설정.
    pub fn config(&self) -> SessionConfig {
        SessionConfig {
            max_dispatch_depth: self.max_dispatch_depth,
            reduced_motion: false,
        }
    }

    /// tick별 입력(재생 순서).
    fn inputs_by_tick(&self) -> BTreeMap<Tick, Vec<&RecordedInput>> {
        let mut by_tick: BTreeMap<Tick, Vec<&RecordedInput>> = BTreeMap::new();
        for input in &self.inputs {
            by_tick.entry(input.tick).or_default().push(input);
        }
        by_tick
    }
}

fn explicit_environment(environment: &EvaluationEnvironment) -> Vec<(EnvironmentKey, TypedValue)> {
    ALL_KEYS
        .iter()
        .filter_map(|key| environment.explicit(*key).map(|v| (*key, v.clone())))
        .collect()
}

/// 세션 입력 로그 → 기록 입력(같은 tick 안 순서 유지).
fn session_inputs(session: &PreviewSession<'_>, out: &mut Vec<RecordedInput>) {
    let root = session.root().clone();
    for (tick, input) in session.input_log() {
        let (instance, kind) = match input {
            TickInput::Pointer { source, input } => (
                root.clone(),
                RecordedKind::Pointer {
                    source: *source,
                    input: *input,
                },
            ),
            TickInput::Event { trigger, payload } => (
                root.clone(),
                RecordedKind::Trigger {
                    trigger: *trigger,
                    payload: payload.clone(),
                },
            ),
            TickInput::InstancePointer {
                instance,
                source,
                input,
            } => (
                instance.clone(),
                RecordedKind::Pointer {
                    source: *source,
                    input: *input,
                },
            ),
            TickInput::InstanceEvent {
                instance,
                trigger,
                payload,
            } => (
                instance.clone(),
                RecordedKind::Trigger {
                    trigger: *trigger,
                    payload: payload.clone(),
                },
            ),
        };
        out.push(RecordedInput {
            tick: *tick,
            instance,
            kind,
        });
    }
}

fn session_motion_changes(session: &PreviewSession<'_>) -> Vec<MotionPreferenceChange> {
    session
        .motion_preference_log()
        .iter()
        .map(|(tick, on)| MotionPreferenceChange {
            tick: *tick,
            instance: session.root().clone(),
            on: *on,
        })
        .collect()
}

impl PreviewRecording {
    /// tick `tick`을 처리한 뒤 적용할 `reduced_motion` 변경.
    fn motion_changes_at(&self, tick: Tick) -> impl Iterator<Item = &MotionPreferenceChange> + '_ {
        self.motion_changes.iter().filter(move |c| c.tick == tick)
    }
}

/// 기록 입력 → 세션 입력(루트면 루트 입력, 아니면 인스턴스 입력).
fn tick_input(root: &InstanceKey, input: &RecordedInput) -> TickInput {
    match (&input.kind, input.instance == *root) {
        (RecordedKind::Pointer { source, input }, true) => TickInput::Pointer {
            source: *source,
            input: *input,
        },
        (RecordedKind::Pointer { source, input: p }, false) => TickInput::InstancePointer {
            instance: input.instance.clone(),
            source: *source,
            input: *p,
        },
        (RecordedKind::Trigger { trigger, payload }, true) => TickInput::Event {
            trigger: *trigger,
            payload: payload.clone(),
        },
        (RecordedKind::Trigger { trigger, payload }, false) => TickInput::InstanceEvent {
            instance: input.instance.clone(),
            trigger: *trigger,
            payload: payload.clone(),
        },
    }
}

/// 컴포넌트 세션의 기록을 만듭니다. `subject_hash`는 [`subject_bytes`]의 SHA-256입니다.
pub fn record_component(
    session: &PreviewSession<'_>,
    component: ComponentRef,
    config: SessionConfig,
    subject_hash: [u8; 32],
) -> PreviewRecording {
    let mut inputs = Vec::new();
    session_inputs(session, &mut inputs);
    PreviewRecording {
        subject: RecordingSubject::Component(component),
        profile: None,
        environment: explicit_environment(session.environment()),
        max_dispatch_depth: config.max_dispatch_depth,
        subject_hash,
        ticks: session.tick(),
        inputs,
        motion_changes: session_motion_changes(session),
    }
}

/// presentation 프리뷰의 기록을 만듭니다. assignment는 View 변수마다 유효 값(지정 또는 default)을 적습니다.
pub fn record_view(
    preview: &PresentationPreview<'_>,
    model: &DocumentModel,
    config: SessionConfig,
    subject_hash: [u8; 32],
) -> PreviewRecording {
    let mut assignment = Vec::new();
    if let Some(definition) = model.view_variants(preview.view()) {
        let mut variables: Vec<ViewVariableId> =
            definition.variables().iter().map(|v| v.id()).collect();
        variables.sort();
        for variable in variables {
            if let Some(value) = preview.assignment().value(variable, definition.variables()) {
                assignment.push((variable, value.clone()));
            }
        }
    }
    // 세션은 서로 독립이므로 tick 순, 같은 tick 안에서는 인스턴스 순, 세션 안에서는 기록 순입니다.
    let mut inputs = Vec::new();
    for instance in preview.instances() {
        if let Some(session) = preview.session(instance) {
            session_inputs(session, &mut inputs);
        }
    }
    inputs.sort_by_key(|input| input.tick);
    let mut motion_changes = Vec::new();
    for instance in preview.instances() {
        if let Some(session) = preview.session(instance) {
            motion_changes.extend(session_motion_changes(session));
        }
    }
    motion_changes.sort_by_key(|change| change.tick);
    PreviewRecording {
        subject: RecordingSubject::View {
            view: preview.view(),
            assignment,
        },
        profile: preview.environment().profile.clone(),
        environment: explicit_environment(&preview.environment().environment),
        max_dispatch_depth: config.max_dispatch_depth,
        subject_hash,
        ticks: preview.tick(),
        inputs,
        motion_changes,
    }
}

fn check_hash(recording: &PreviewRecording, current: [u8; 32]) -> Result<(), ReplayError> {
    if recording.subject_hash == current {
        Ok(())
    } else {
        Err(ReplayError::SubjectChanged {
            recorded: recording.subject_hash,
            current,
        })
    }
}

/// View presentation 기록을 재생합니다. `current_hash`는 지금 문서의 [`subject_bytes`] SHA-256(같은 `context`로 계산),
/// `context`는 기록한 profile로 다시 만든 override Context(profile이 없으면 `None`)입니다. 기록한 tick 수만큼 나아간 프리뷰를 돌려줍니다.
pub fn replay_view<'a>(
    doc: PreviewDocument<'a>,
    recording: &PreviewRecording,
    current_hash: [u8; 32],
    context: Option<ContextSet>,
) -> Result<PresentationPreview<'a>, ReplayError> {
    check_hash(recording, current_hash)?;
    let RecordingSubject::View { view, assignment } = &recording.subject else {
        return Err(ReplayError::WrongSubject);
    };
    let assignment = assignment
        .iter()
        .fold(Assignment::new(), |acc, (variable, value)| {
            acc.with(*variable, value.clone())
        });
    let mut preview = PresentationPreview::open_assignment(
        doc,
        *view,
        None,
        assignment,
        recording.fixed_environment(context)?,
        recording.config(),
    )
    .map_err(|e| ReplayError::Presentation(Box::new(e)))?;
    let apply_motion = |preview: &mut PresentationPreview<'a>, tick: Tick| {
        for change in recording.motion_changes_at(tick) {
            let Some(scene) = change.instance.ids().first() else {
                continue;
            };
            if let Some(session) = preview.session_mut(*scene) {
                session.set_reduced_motion(change.on);
            }
        }
    };
    apply_motion(&mut preview, 0);
    let mut by_tick = recording.inputs_by_tick();
    for tick in 1..=recording.ticks {
        let inputs = by_tick
            .remove(&tick)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|input| {
                let scene = *input.instance.ids().first()?;
                let root = preview.session(scene)?.root().clone();
                Some(PresentationInput {
                    instance: scene,
                    input: tick_input(&root, input),
                })
            })
            .collect();
        preview.advance(inputs);
        apply_motion(&mut preview, tick);
    }
    Ok(preview)
}

/// 컴포넌트 기록을 재생합니다(Property default, Context 없음).
pub fn replay_component<'a>(
    library: &'a ComponentLibrary,
    tokens: &'a TokenRegistry,
    bindings: &'a BindingSet,
    motions: &'a MotionSet,
    recording: &PreviewRecording,
    current_hash: [u8; 32],
) -> Result<PreviewSession<'a>, ReplayError> {
    check_hash(recording, current_hash)?;
    let RecordingSubject::Component(component) = recording.subject else {
        return Err(ReplayError::WrongSubject);
    };
    let fixed = recording.fixed_environment(None)?;
    let mut session = PreviewSession::open(
        library,
        tokens,
        bindings,
        motions,
        crate::session::SessionSubject::component(library, component),
        crate::session::SessionOptions {
            config: recording.config(),
            environment: &fixed.environment,
            context: None,
        },
    )
    .map_err(|e| ReplayError::Session(Box::new(e)))?;
    let root = session.root().clone();
    for change in recording.motion_changes_at(0) {
        session.set_reduced_motion(change.on);
    }
    let mut by_tick = recording.inputs_by_tick();
    for tick in 1..=recording.ticks {
        let inputs = by_tick
            .remove(&tick)
            .unwrap_or_default()
            .into_iter()
            .map(|input| tick_input(&root, input))
            .collect();
        session.advance(inputs);
        for change in recording.motion_changes_at(tick) {
            session.set_reduced_motion(change.on);
        }
    }
    Ok(session)
}

/// 기록 대상 문서 입력의 canonical bytes(호스트가 SHA-256을 계산해 `subject-hash`로 씁니다). 컴포넌트 library, binding
/// (id 순), MotionSpec, 토큰(scope·id 순)과 View 대상이면 View 정의 subtree node record·Context·View 변수 model입니다.
///
/// `context`는 프리뷰가 실제로 쓴 Target Profile override Context([`FixedEnvironment::context`])입니다. 주면 문서 Context
/// 대신 그 set을 넣습니다. 그래서 profile override가 바뀐 프로젝트에서 같은 profile로 다시 만든 Context도 hash가 달라 재생을
/// 거부합니다. 없으면(profile 없음) 문서 Context입니다. 컴포넌트 대상은 Context를 쓰지 않으므로 무시합니다.
pub fn subject_bytes(
    doc: PreviewDocument<'_>,
    subject: &RecordingSubject,
    context: Option<&ContextSet>,
) -> Vec<u8> {
    let mut out = Vec::new();
    let section = |out: &mut Vec<u8>, bytes: &[u8]| {
        out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        out.extend_from_slice(bytes);
    };
    section(&mut out, &doc.library.encode());
    let mut bindings: Vec<_> = doc.bindings.iter().collect();
    bindings.sort_by_key(|b| b.id());
    let mut binding_bytes = Vec::new();
    for binding in bindings {
        section(&mut binding_bytes, &binding.to_bytes().unwrap_or_default());
    }
    section(&mut out, &binding_bytes);
    section(&mut out, &doc.motions.encode());
    let mut tokens: Vec<_> = doc.tokens.tokens().collect();
    tokens.sort_by_key(|(scope, definition)| (*scope, definition.id()));
    let mut token_bytes = Vec::new();
    for (scope, definition) in tokens {
        let (tag, owner) = match scope {
            TokenScope::Project => (0x01u8, None),
            TokenScope::Library(id) => (0x02, Some(id)),
            TokenScope::Document(id) => (0x03, Some(id)),
        };
        token_bytes.push(tag);
        if let Some(owner) = owner {
            token_bytes.extend_from_slice(&owner.to_bytes());
        }
        token_bytes.extend_from_slice(&definition.id().id().to_bytes());
        section(
            &mut token_bytes,
            &definition
                .default_expression()
                .to_canonical_bytes()
                .unwrap_or_default(),
        );
    }
    section(&mut out, &token_bytes);
    match subject {
        RecordingSubject::Component(component) => {
            out.push(0x01);
            out.extend_from_slice(&component.id().to_bytes());
        }
        RecordingSubject::View { view, .. } => {
            out.push(0x02);
            out.extend_from_slice(&view.to_bytes());
            let root = doc
                .model
                .definition()
                .pages
                .iter()
                .flat_map(|page| page.views.iter())
                .find(|v| v.id == *view)
                .map(|v| v.root_frame);
            let mut records = Vec::new();
            let mut stack: Vec<StableId> = root.into_iter().collect();
            while let Some(node) = stack.pop() {
                if let Some(record) = doc.model.record(node) {
                    section(&mut records, &encode_node_record(&record));
                }
                stack.extend(doc.model.children_in_order(node).into_iter().rev());
            }
            section(&mut out, &records);
            match context {
                Some(set) => {
                    out.push(0x02);
                    section(&mut out, &set.encode());
                }
                None => {
                    out.push(0x01);
                    section(&mut out, &doc.model.context().encode());
                }
            }
            section(
                &mut out,
                &doc.model
                    .view_variants(*view)
                    .map(|m| m.encode())
                    .unwrap_or_default(),
            );
        }
    }
    out
}
