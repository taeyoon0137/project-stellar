//! 제한 YAML loader (IV.1.2).
//!
//! `yaml-rust2` event API를 감싸 단일 document의 매핑/시퀀스/스칼라만 허용합니다. anchor,
//! alias, custom tag(core schema·verbatim 포함), merge key(`<<`), 비스칼라(복합) 매핑 키,
//! 중복 매핑 키, 다중 document를 위치(line/column)를 포함한 고유 오류로 거부합니다. 스칼라는
//! 암시적 타입 추론 없이 문자열로 보존합니다(IV.1.4).
//!
//! 중복 키는 같은 매핑 안에서만 판정하며, 마지막 값으로 덮어쓰지 않고 거부합니다(IV.1.3).
//!
//! 입력 맨 앞의 UTF-8 BOM(U+FEFF) 하나는 인코딩 표시로 보고 건너뜁니다(ADR-0149 결정 1). 그래서 BOM이 첫 키의 일부가
//! 되지 않고, 오류 위치의 줄·열도 BOM 다음 문자부터 셉니다. writer는 BOM을 쓰지 않습니다.
//!
//! 오류 위치의 줄과 열은 모두 1부터 셉니다(열은 문자 단위). 하위 parser marker의 열은 0부터라 1을 더합니다(ADR-0149
//! 결정 2). [`load_restricted_located`]는 값 tree와 같은 모양의 위치 tree([`Located`])도 돌려줍니다. 손으로 고친 원본의
//! node 줄 범위와 의미 오류 위치를 찾는 데 씁니다.
//!
//! 적대적 입력 방어(XVI.6.1 fuzz 결과, 기술 아키텍처 37.2 깊이·개수 제한):
//! - 입력 크기 상한 [`MAX_INPUT_BYTES`]를 넘으면 파싱 전에 거부합니다.
//! - YAML 1.2 `c-printable`이 아닌 문자(NUL 등 제어 문자)를 거부합니다. 하위 scanner는 NUL을
//!   입력 끝으로 취급해 뒤 내용을 조용히 버리므로, 거부하지 않으면 Git이 보는 내용과 Stellar가
//!   읽는 내용이 달라집니다.
//! - 하위 parser의 재귀 `load` 대신 event를 하나씩 당겨 처리합니다(깊은 block 중첩에서 stack
//!   overflow 없음). 컨테이너 중첩은 [`MAX_NESTING_DEPTH`]까지만 허용합니다.
//! - 이벤트 하나를 만들기 위한 scanner 선읽기를 [`MAX_EVENT_LOOKAHEAD_CHARS`]로 제한합니다. 하위
//!   scanner는 key가 될 수 있는 위치(예: 문서 최상위)의 flow collection을 끝까지 token(약 128
//!   bytes/개)으로 버퍼링한 뒤 첫 이벤트를 내므로, 이 상한이 없으면 입력 1 byte당 수백 bytes를
//!   할당합니다.
//! - 중복 키 판정은 매핑마다 키 hash 집합을 써서 선형 시간에 수행합니다(키 수 제곱 시간 없음).
//!   hash가 겹칠 때만 실제 키를 비교합니다.

use std::cell::Cell;
use std::collections::hash_map::RandomState;
use std::collections::HashSet;
use std::hash::BuildHasher;
use std::rc::Rc;

use yaml_rust2::parser::{Event, MarkedEventReceiver, Parser};
use yaml_rust2::scanner::Marker;

use crate::yaml::YamlValue;

/// 입력 크기 상한(bytes). 매니페스트·잠금 파일은 작은 설정 파일이므로 넉넉한 상한입니다.
pub const MAX_INPUT_BYTES: usize = 1024 * 1024;

/// 컨테이너(매핑·시퀀스) 중첩 깊이 상한.
pub const MAX_NESTING_DEPTH: usize = 64;

/// 이벤트 하나를 만들기 위해 scanner가 미리 읽을 수 있는 문자 수 상한.
///
/// 단일 스칼라, 버퍼링되는 하나의 flow collection, 연속된 주석·공백이 이 길이를 넘으면
/// 거부합니다.
pub const MAX_EVENT_LOOKAHEAD_CHARS: usize = 32 * 1024;

/// loader 오류 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoaderErrorKind {
    /// anchor 정의.
    Anchor,
    /// alias 참조.
    Alias,
    /// custom tag.
    CustomTag,
    /// merge key(`<<`).
    MergeKey,
    /// 비스칼라(복합) 매핑 키.
    NonScalarKey,
    /// 중복 매핑 키.
    DuplicateKey,
    /// 다중 document.
    MultipleDocuments,
    /// 빈 document.
    EmptyDocument,
    /// 하위 파서 오류.
    Parse,
    /// 입력 크기 상한 초과.
    InputTooLarge,
    /// `c-printable`이 아닌 문자(제어 문자 등).
    NonPrintable,
    /// 컨테이너 중첩 깊이 상한 초과.
    NestingTooDeep,
    /// 이벤트 하나에 필요한 선읽기 상한 초과(과도하게 긴 스칼라·flow collection·주석).
    LookaheadTooLarge,
}

impl LoaderErrorKind {
    /// 고유 오류 코드 문자열.
    pub fn code(self) -> &'static str {
        match self {
            LoaderErrorKind::Anchor => "anchor",
            LoaderErrorKind::Alias => "alias",
            LoaderErrorKind::CustomTag => "custom-tag",
            LoaderErrorKind::MergeKey => "merge-key",
            LoaderErrorKind::NonScalarKey => "non-scalar-key",
            LoaderErrorKind::DuplicateKey => "duplicate-key",
            LoaderErrorKind::MultipleDocuments => "multiple-documents",
            LoaderErrorKind::EmptyDocument => "empty-document",
            LoaderErrorKind::Parse => "parse",
            LoaderErrorKind::InputTooLarge => "input-too-large",
            LoaderErrorKind::NonPrintable => "non-printable",
            LoaderErrorKind::NestingTooDeep => "nesting-too-deep",
            LoaderErrorKind::LookaheadTooLarge => "lookahead-too-large",
        }
    }
}

/// 위치를 포함한 loader 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoaderError {
    /// 오류 종류.
    pub kind: LoaderErrorKind,
    /// 1-기반 줄. 위치가 없는 오류(입력 크기 초과, 빈 document)는 0입니다.
    pub line: usize,
    /// 1-기반 열(문자 단위). 위치가 없는 오류는 0입니다.
    pub col: usize,
    /// 사람이 읽는 메시지.
    pub message: String,
}

impl std::fmt::Display for LoaderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "[{}] {}:{} {}",
            self.kind.code(),
            self.line,
            self.col,
            self.message
        )
    }
}

impl std::error::Error for LoaderError {}

/// 원본 안 위치. 줄과 열은 1부터 세고, 열은 문자 단위입니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    /// 1-기반 줄.
    pub line: usize,
    /// 1-기반 열.
    pub col: usize,
}

impl Position {
    fn of(mark: Marker) -> Position {
        Position {
            line: mark.line(),
            col: mark.col() + 1,
        }
    }
}

/// [`YamlValue`]와 같은 모양의 위치 tree([`load_restricted_located`]).
///
/// 컨테이너의 `start`·`end`는 하위 parser event 위치 그대로입니다. block sequence의 `start`는 첫 `-`, flow
/// collection의 `start`·`end`는 여는·닫는 괄호입니다. block mapping의 `start`는 첫 키 뒤 `:`이고, block
/// collection의 `end`는 그 collection 다음에 오는 token(다음 `-`, 바깥 키, 입력 끝)입니다. 키 위치는 매핑의
/// `entries`에 있습니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Located {
    /// 스칼라 시작.
    Scalar(Position),
    /// 시퀀스.
    Sequence {
        /// 시작 event 위치.
        start: Position,
        /// 끝 event 위치.
        end: Position,
        /// 항목(값 tree와 같은 순서).
        items: Vec<Located>,
    },
    /// 매핑.
    Mapping {
        /// 시작 event 위치.
        start: Position,
        /// 끝 event 위치.
        end: Position,
        /// (키 위치, 값 위치). 값 tree의 키 순서와 같습니다.
        entries: Vec<(Position, Located)>,
    },
}

impl Located {
    /// 값의 첫 내용 위치: 스칼라는 시작, 컨테이너는 시작 event와 첫 키·항목 가운데 앞선 곳.
    pub fn first(&self) -> Position {
        match self {
            Located::Scalar(at) => *at,
            Located::Sequence { start, items, .. } => items
                .first()
                .map_or(*start, |item| (*start).min(item.first())),
            Located::Mapping { start, entries, .. } => entries
                .first()
                .map_or(*start, |(key, _)| (*start).min(*key)),
        }
    }

    /// 컨테이너의 끝 event 위치(스칼라는 `None`).
    pub fn end(&self) -> Option<Position> {
        match self {
            Located::Scalar(_) => None,
            Located::Sequence { end, .. } | Located::Mapping { end, .. } => Some(*end),
        }
    }
}

/// 위치 tree를 만드는 중인 컨테이너.
enum LocatedContainer {
    Sequence {
        start: Position,
        items: Vec<Located>,
    },
    Mapping {
        start: Position,
        entries: Vec<(Position, Located)>,
        pending_key: Option<Position>,
    },
}

/// 위치 tree 기록([`load_restricted_located`]만 씀). 값 stack과 같은 깊이로 움직입니다.
#[derive(Default)]
struct LocatedStack {
    stack: Vec<LocatedContainer>,
    root: Option<Located>,
}

impl LocatedStack {
    fn push(&mut self, located: Located) {
        match self.stack.last_mut() {
            None => {
                if self.root.is_none() {
                    self.root = Some(located);
                }
            }
            Some(LocatedContainer::Sequence { items, .. }) => items.push(located),
            Some(LocatedContainer::Mapping {
                entries,
                pending_key,
                ..
            }) => match pending_key.take() {
                Some(key) => entries.push((key, located)),
                None => *pending_key = Some(located.first()),
            },
        }
    }
}

enum Container {
    Sequence(Vec<YamlValue>),
    Mapping {
        pairs: Vec<(YamlValue, YamlValue)>,
        pending_key: Option<YamlValue>,
        /// 이미 나온 키의 hash(중복 키 선형 시간 판정).
        key_hashes: HashSet<u64>,
    },
}

struct RestrictedReceiver {
    stack: Vec<Container>,
    root: Option<YamlValue>,
    document_count: usize,
    error: Option<LoaderError>,
    /// 키 hash용 무작위 seed hasher(입력이 hash 충돌을 고를 수 없음).
    hasher: RandomState,
    /// 위치 tree 기록. [`load_restricted`]에서는 `None`이라 비용이 없습니다.
    located: Option<LocatedStack>,
}

impl RestrictedReceiver {
    fn new(track_positions: bool) -> RestrictedReceiver {
        RestrictedReceiver {
            stack: Vec::new(),
            root: None,
            document_count: 0,
            error: None,
            hasher: RandomState::new(),
            located: track_positions.then(LocatedStack::default),
        }
    }

    /// 컨테이너를 엽니다. 중첩 깊이 상한을 넘으면 오류를 기록합니다.
    fn open_container(&mut self, container: Container, mark: Marker) {
        if self.stack.len() >= MAX_NESTING_DEPTH {
            self.set_error(
                LoaderErrorKind::NestingTooDeep,
                mark,
                "컨테이너 중첩 깊이 상한을 넘었습니다",
            );
        } else {
            if let Some(located) = &mut self.located {
                let start = Position::of(mark);
                located.stack.push(match container {
                    Container::Sequence(_) => LocatedContainer::Sequence {
                        start,
                        items: Vec::new(),
                    },
                    Container::Mapping { .. } => LocatedContainer::Mapping {
                        start,
                        entries: Vec::new(),
                        pending_key: None,
                    },
                });
            }
            self.stack.push(container);
        }
    }

    /// 끝난 컨테이너의 위치를 닫아 부모에 넣습니다.
    fn close_located(&mut self, mark: Marker) {
        let Some(located) = &mut self.located else {
            return;
        };
        let end = Position::of(mark);
        let closed = match located.stack.pop() {
            Some(LocatedContainer::Sequence { start, items }) => {
                Located::Sequence { start, end, items }
            }
            Some(LocatedContainer::Mapping { start, entries, .. }) => Located::Mapping {
                start,
                end,
                entries,
            },
            None => return,
        };
        located.push(closed);
    }

    fn set_error(&mut self, kind: LoaderErrorKind, mark: Marker, message: &str) {
        if self.error.is_none() {
            // 하위 parser marker의 열은 0부터 셉니다. 1-기반으로 맞춥니다(ADR-0149 결정 2).
            self.error = Some(LoaderError {
                kind,
                line: mark.line(),
                col: mark.col() + 1,
                message: message.to_string(),
            });
        }
    }

    /// 값을 현재 컨테이너에 넣습니다. merge key 발견 시 `Err`.
    fn push_value(&mut self, value: YamlValue) -> Result<(), LoaderErrorKind> {
        let hasher = &self.hasher;
        match self.stack.last_mut() {
            None => {
                if self.root.is_none() {
                    self.root = Some(value);
                }
                Ok(())
            }
            Some(Container::Sequence(items)) => {
                items.push(value);
                Ok(())
            }
            Some(Container::Mapping {
                pairs,
                pending_key,
                key_hashes,
            }) => {
                if pending_key.is_none() {
                    // 키 위치: 스칼라만 허용. `<<`는 merge key로 거부, 시퀀스·매핑 복합 키도 거부.
                    // 같은 매핑 안의 중복 키는 거부합니다(마지막 값 덮어쓰기 금지).
                    match &value {
                        YamlValue::Scalar(key) if key == "<<" => {
                            return Err(LoaderErrorKind::MergeKey)
                        }
                        YamlValue::Scalar(key) => {
                            // 새 hash면 중복이 아님. hash가 겹칠 때만 실제 키를 비교합니다.
                            if !key_hashes.insert(hasher.hash_one(key.as_str()))
                                && pairs.iter().any(|(existing, _)| existing == &value)
                            {
                                return Err(LoaderErrorKind::DuplicateKey);
                            }
                            *pending_key = Some(value);
                        }
                        _ => return Err(LoaderErrorKind::NonScalarKey),
                    }
                } else {
                    let key = pending_key.take().expect("pending key present");
                    pairs.push((key, value));
                }
                Ok(())
            }
        }
    }

    fn finish_value(&mut self, value: YamlValue, mark: Marker) {
        if let Err(kind) = self.push_value(value) {
            let message = match kind {
                LoaderErrorKind::MergeKey => "merge key(<<)는 허용되지 않습니다",
                LoaderErrorKind::NonScalarKey => "매핑 키는 스칼라만 허용됩니다",
                LoaderErrorKind::DuplicateKey => "중복 매핑 키는 허용되지 않습니다",
                _ => "허용되지 않는 구조입니다",
            };
            self.set_error(kind, mark, message);
        }
    }
}

impl MarkedEventReceiver for RestrictedReceiver {
    fn on_event(&mut self, event: Event, mark: Marker) {
        if self.error.is_some() {
            return;
        }
        match event {
            Event::Nothing | Event::StreamStart | Event::StreamEnd | Event::DocumentEnd => {}
            Event::DocumentStart => {
                self.document_count += 1;
                if self.document_count > 1 {
                    self.set_error(
                        LoaderErrorKind::MultipleDocuments,
                        mark,
                        "다중 document는 허용되지 않습니다",
                    );
                }
            }
            Event::Alias(_) => {
                self.set_error(LoaderErrorKind::Alias, mark, "alias는 허용되지 않습니다");
            }
            Event::Scalar(value, _style, anchor_id, tag) => {
                if anchor_id != 0 {
                    self.set_error(LoaderErrorKind::Anchor, mark, "anchor는 허용되지 않습니다");
                } else if tag.is_some() {
                    self.set_error(
                        LoaderErrorKind::CustomTag,
                        mark,
                        "custom tag는 허용되지 않습니다",
                    );
                } else {
                    self.finish_value(YamlValue::Scalar(value), mark);
                    if let Some(located) = &mut self.located {
                        located.push(Located::Scalar(Position::of(mark)));
                    }
                }
            }
            Event::SequenceStart(anchor_id, tag) => {
                if anchor_id != 0 {
                    self.set_error(LoaderErrorKind::Anchor, mark, "anchor는 허용되지 않습니다");
                } else if tag.is_some() {
                    self.set_error(
                        LoaderErrorKind::CustomTag,
                        mark,
                        "custom tag는 허용되지 않습니다",
                    );
                } else {
                    self.open_container(Container::Sequence(Vec::new()), mark);
                }
            }
            Event::SequenceEnd => {
                if let Some(Container::Sequence(items)) = self.stack.pop() {
                    self.finish_value(YamlValue::Sequence(items), mark);
                    self.close_located(mark);
                }
            }
            Event::MappingStart(anchor_id, tag) => {
                if anchor_id != 0 {
                    self.set_error(LoaderErrorKind::Anchor, mark, "anchor는 허용되지 않습니다");
                } else if tag.is_some() {
                    self.set_error(
                        LoaderErrorKind::CustomTag,
                        mark,
                        "custom tag는 허용되지 않습니다",
                    );
                } else {
                    self.open_container(
                        Container::Mapping {
                            pairs: Vec::new(),
                            pending_key: None,
                            key_hashes: HashSet::new(),
                        },
                        mark,
                    );
                }
            }
            Event::MappingEnd => {
                if let Some(Container::Mapping { pairs, .. }) = self.stack.pop() {
                    self.finish_value(YamlValue::Mapping(pairs), mark);
                    self.close_located(mark);
                }
            }
        }
    }
}

/// scanner 선읽기 계측 상태(loader와 문자 iterator가 공유).
struct Lookahead {
    /// 지금까지 scanner에 건넨 문자 수.
    consumed: Cell<usize>,
    /// 마지막 이벤트를 받은 시점의 `consumed`.
    base: Cell<usize>,
    /// 상한을 넘어 입력 끝을 돌려주었는지.
    exceeded: Cell<bool>,
}

/// 이벤트 사이 선읽기가 [`MAX_EVENT_LOOKAHEAD_CHARS`]를 넘으면 입력 끝(`None`)을 돌려주는 문자
/// iterator. 그 뒤 loader는 결과와 무관하게 [`LoaderErrorKind::LookaheadTooLarge`]로 거부합니다.
struct BudgetedChars<'a> {
    chars: std::str::Chars<'a>,
    lookahead: Rc<Lookahead>,
}

impl Iterator for BudgetedChars<'_> {
    type Item = char;

    fn next(&mut self) -> Option<char> {
        let lookahead = &self.lookahead;
        if lookahead.exceeded.get() {
            return None;
        }
        if lookahead.consumed.get() - lookahead.base.get() >= MAX_EVENT_LOOKAHEAD_CHARS {
            lookahead.exceeded.set(true);
            return None;
        }
        let c = self.chars.next()?;
        lookahead.consumed.set(lookahead.consumed.get() + 1);
        Some(c)
    }
}

/// YAML 1.2 `c-printable` 문자인지 판정합니다.
fn is_c_printable(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n'
            | '\r'
            | '\u{20}'..='\u{7e}'
            | '\u{85}'
            | '\u{a0}'..='\u{d7ff}'
            | '\u{e000}'..='\u{fffd}'
            | '\u{10000}'..='\u{10ffff}'
    )
}

/// 첫 `c-printable`이 아닌 문자의 (1-기반 줄, 1-기반 열, 문자)를 찾습니다.
fn find_non_printable(input: &str) -> Option<(usize, usize, char)> {
    let (mut line, mut col) = (1, 1);
    for c in input.chars() {
        if !is_c_printable(c) {
            return Some((line, col, c));
        }
        if c == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    None
}

/// 문자 index의 (1-기반 줄, 1-기반 열).
fn char_position(input: &str, char_index: usize) -> (usize, usize) {
    let (mut line, mut col) = (1, 1);
    for c in input.chars().take(char_index) {
        if c == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

/// 맨 앞 UTF-8 BOM 하나를 뗍니다(모듈 문서).
fn strip_bom(input: &str) -> &str {
    input.strip_prefix('\u{feff}').unwrap_or(input)
}

/// 제한 YAML 문자열을 [`YamlValue`] 트리로 로드합니다.
///
/// 크기 상한·문자 집합을 먼저 검사한 뒤, 하위 parser에서 이벤트를 하나씩 당겨 처리합니다.
pub fn load_restricted(input: &str) -> Result<YamlValue, LoaderError> {
    load(input, false).map(|(value, _)| value)
}

/// [`load_restricted`]와 같은 규칙으로 읽고, 값 tree와 같은 모양의 위치 tree도 돌려줍니다.
///
/// 위치를 기록하는 비용이 있어 오류 위치 찾기·node 줄 범위처럼 위치가 필요한 곳에서만 씁니다.
pub fn load_restricted_located(input: &str) -> Result<(YamlValue, Located), LoaderError> {
    load(input, true).map(|(value, located)| {
        (
            value,
            located.expect("위치 기록을 켜면 값과 함께 위치 tree가 있습니다"),
        )
    })
}

fn load(input: &str, track_positions: bool) -> Result<(YamlValue, Option<Located>), LoaderError> {
    if input.len() > MAX_INPUT_BYTES {
        return Err(LoaderError {
            kind: LoaderErrorKind::InputTooLarge,
            line: 0,
            col: 0,
            message: format!(
                "입력이 {} bytes로 상한 {MAX_INPUT_BYTES} bytes를 넘습니다",
                input.len()
            ),
        });
    }
    let input = strip_bom(input);
    if let Some((line, col, c)) = find_non_printable(input) {
        return Err(LoaderError {
            kind: LoaderErrorKind::NonPrintable,
            line,
            col,
            message: format!("허용되지 않는 문자 U+{:04X}", u32::from(c)),
        });
    }

    let lookahead = Rc::new(Lookahead {
        consumed: Cell::new(0),
        base: Cell::new(0),
        exceeded: Cell::new(false),
    });
    let mut parser = Parser::new(BudgetedChars {
        chars: input.chars(),
        lookahead: Rc::clone(&lookahead),
    });
    let mut receiver = RestrictedReceiver::new(track_positions);
    loop {
        let next = parser.next_token();
        // 선읽기 상한을 넘었으면 scanner가 본 입력 끝은 가짜이므로 결과와 무관하게 거부합니다.
        if lookahead.exceeded.get() {
            let (line, col) = char_position(input, lookahead.base.get());
            return Err(LoaderError {
                kind: LoaderErrorKind::LookaheadTooLarge,
                line,
                col,
                message: format!(
                    "이벤트 하나에 {MAX_EVENT_LOOKAHEAD_CHARS}자를 넘는 선읽기가 필요합니다\
                     (너무 긴 스칼라·flow collection·주석)"
                ),
            });
        }
        lookahead.base.set(lookahead.consumed.get());
        match next {
            Ok((event, mark)) => {
                let end = matches!(event, Event::StreamEnd);
                receiver.on_event(event, mark);
                // 첫 오류에서 멈춥니다(이후 입력은 결과에 영향 없음).
                if end || receiver.error.is_some() {
                    break;
                }
            }
            Err(scan_error) => {
                let mark = scan_error.marker();
                return Err(LoaderError {
                    kind: LoaderErrorKind::Parse,
                    line: mark.line(),
                    col: mark.col() + 1,
                    message: scan_error.info().to_string(),
                });
            }
        }
    }
    if let Some(error) = receiver.error {
        return Err(error);
    }
    let located = receiver.located.and_then(|located| located.root);
    let value = receiver.root.ok_or(LoaderError {
        kind: LoaderErrorKind::EmptyDocument,
        line: 0,
        col: 0,
        message: "빈 document는 허용되지 않습니다".to_string(),
    })?;
    Ok((value, located))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err(input: &str) -> LoaderError {
        load_restricted(input).expect_err("거부되어야 함")
    }

    #[test]
    fn rejects_top_level_duplicate_key() {
        // 마지막 값 덮어쓰기 금지: 중복 키는 거부.
        let e = err("a: 1\na: 2\n");
        assert_eq!(e.kind.code(), "duplicate-key");
        // 두 번째 키 위치를 가리킴(줄·열 모두 1부터).
        assert_eq!((e.line, e.col), (2, 1));
    }

    // --- XVI.6.1: fuzz가 찾은 적대적 입력 방어 ---

    #[test]
    fn deep_block_nesting_is_rejected_without_stack_overflow() {
        // 재귀 load였다면 2 MiB stack thread에서 stack overflow로 abort.
        let deep = format!("{}x\n", "- ".repeat(100_000));
        assert_eq!(err(&deep).kind.code(), "nesting-too-deep");
        let mut mapping = String::new();
        for i in 0..200 {
            mapping.push_str(&" ".repeat(i));
            mapping.push_str("k:\n");
        }
        assert_eq!(err(&mapping).kind.code(), "nesting-too-deep");
    }
}
