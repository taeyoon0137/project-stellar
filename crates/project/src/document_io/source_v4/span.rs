//! node → 파일·줄 범위 표(V.10.10, ADR-0077 결정 6, ADR-0149 결정 3)와 원본 안 위치 찾기.
//!
//! 디스크 원본은 사람·에이전트·`git merge`가 고친 파일일 수 있습니다. [`node_spans`]는 reader와 같은 제한 loader로
//! 파일을 읽어 최상위 `nodes` 목록 항목의 범위를 loader event 위치로 찾습니다. 그래서 reader가 받아들이는 손 편집
//! (들여쓰기, 따옴표 없는 id, `- id:` 압축 표기, id가 첫 키가 아님, 항목 안 빈 줄·주석, flow 표기)에서도 줄 번호가 그
//! 파일 기준으로 맞습니다.
//!
//! - 항목 시작 줄은 항목 표시 `-`가 있는 줄입니다(`-`와 첫 내용 사이에는 공백·빈 줄·주석만 올 수 있음). `-`가 없는 flow
//!   항목은 첫 내용 줄입니다.
//! - 항목 끝 줄은 다음 항목(또는 목록 다음 token) 앞의 마지막 내용 줄입니다. 빈 줄과 주석만 있는 줄은 넣지 않습니다.
//!   flow 항목은 닫는 괄호 줄입니다. 마지막 값이 block scalar(`|`, `>`)면 내용 들여쓰기 이상인 `#` 줄은 내용이라 넣고,
//!   그보다 덜 들여쓴 `#` 줄은 주석이라 뺍니다. 내용 들여쓰기는 위치 tree가 주는 첫 내용 줄의 열입니다(명시 들여쓰기
//!   표시 `|N`도 scanner가 그 열에서 내용을 시작함). 마지막 값이 여러 줄 따옴표 문자열이면 닫는 따옴표 줄까지 넣습니다
//!   (그 안의 `#`로 시작하는 줄도 문자열 내용).
//!
//! [`canonical_node_spans`]는 writer가 방금 쓴 텍스트 전용의 빠른 줄 스캔입니다. canonical writer는 항목을 `  -` 한 줄로
//! 시작하고 첫 키 `    id: "<StableId>"`를 쓰며 문자열을 한 줄로 escape하므로, 같은 텍스트에서 [`node_spans`]와 같은
//! 결과를 냅니다. 저장마다 파일을 다시 parse하지 않으려고 둡니다.
//!
//! [`locate`]·[`locate_unknown_key`]는 읽기 오류의 줄·열을, [`conflict_marker`]는 남은 Git 병합 충돌 표시를
//! 찾습니다(ADR-0149 결정 5·6). 오류 경로에서만 부릅니다.

use std::collections::BTreeMap;

use stellar_core_types::ids::StableId;

use crate::yaml::{load_restricted_located, Located, Position, YamlValue};

/// 한 node의 원본 위치. 줄 번호는 1부터, 끝 줄을 포함합니다.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SourceSpan {
    /// `design/` 기준 상대 경로(`/` 구분).
    pub file: String,
    /// 항목 시작 줄(`-`).
    pub start_line: u32,
    /// 항목 마지막 내용 줄.
    pub end_line: u32,
}

/// 프로젝트 전체의 node 위치 표.
pub type SpanTable = BTreeMap<StableId, SourceSpan>;

/// Locate the declarations used by a saved property query, including references
/// inside a node and View. Never reinterpret an ID mentioned in a scalar value
/// as the location that owns that declaration. Ambiguous IDs have no location.
pub fn declaration_spans(
    files: &BTreeMap<String, String>,
    wanted: &std::collections::BTreeSet<StableId>,
) -> SpanTable {
    let mut spans = BTreeMap::new();
    for (file, text) in files {
        // Avoid building a YAML location tree for unrelated Views. An escaped
        // ID may have no literal spelling in the file, so parse it normally.
        if !text.contains('\\')
            && !text
                .split(|c: char| !(c.is_ascii_hexdigit() || c == '-'))
                .any(|word| {
                    word.len() == 36
                        && word
                            .parse::<StableId>()
                            .is_ok_and(|id| wanted.contains(&id))
                })
        {
            continue;
        }
        let Ok((value, located)) = load_restricted_located(text) else {
            continue;
        };
        let lines = Lines::new(text);
        let mut pending = vec![(&value, &located)];
        while let Some((value, at)) = pending.pop() {
            let (YamlValue::Mapping(pairs), Located::Mapping { entries, .. }) = (value, at) else {
                continue;
            };
            for ((key, child), (_, location)) in pairs.iter().zip(entries) {
                match (key.as_scalar(), child, location) {
                    (
                        Some(
                            "nodes" | "bindings" | "tokens" | "variants" | "keys" | "provisions"
                            | "properties" | "slots" | "local-tokens",
                        ),
                        YamlValue::Sequence(items),
                        Located::Sequence {
                            items: positions, ..
                        },
                    ) => {
                        for (item, position) in items.iter().zip(positions) {
                            if item.get("$ref").is_some() {
                                continue;
                            }
                            if let Some(id) = item
                                .get("id")
                                .and_then(YamlValue::as_scalar)
                                .and_then(|id| id.parse::<StableId>().ok())
                                .filter(|id| wanted.contains(id))
                            {
                                let (start, end) = lines.item_lines(position);
                                spans
                                    .entry(id)
                                    .and_modify(|span| *span = None)
                                    .or_insert_with(|| {
                                        Some(SourceSpan {
                                            file: file.clone(),
                                            start_line: u32::try_from(start).unwrap_or(u32::MAX),
                                            end_line: u32::try_from(end).unwrap_or(u32::MAX),
                                        })
                                    });
                            }
                            if item.get("bindings").is_some() {
                                pending.push((item, position));
                            }
                        }
                    }
                    (_, YamlValue::Mapping(_), _) => pending.push((child, location)),
                    _ => {}
                }
            }
        }
    }
    spans
        .into_iter()
        .filter_map(|(id, span)| span.map(|s| (id, s)))
        .collect()
}

/// 원본 파일의 줄(맨 앞 BOM은 loader처럼 뗌).
struct Lines<'a>(Vec<&'a str>);

impl<'a> Lines<'a> {
    fn new(text: &'a str) -> Lines<'a> {
        Lines(
            text.strip_prefix('\u{feff}')
                .unwrap_or(text)
                .lines()
                .collect(),
        )
    }

    fn line(&self, line: usize) -> &'a str {
        line.checked_sub(1)
            .and_then(|index| self.0.get(index))
            .copied()
            .unwrap_or("")
    }

    /// 빈 줄이거나 주석만 있는 줄.
    fn is_blank(&self, line: usize) -> bool {
        let trimmed = self.line(line).trim();
        trimmed.is_empty() || trimmed.starts_with('#')
    }

    /// `at` 자리의 문자.
    fn char_at(&self, at: Position) -> Option<char> {
        self.line(at.line).chars().nth(at.col.checked_sub(1)?)
    }

    /// flow collection(`{…}`, `[…]`)인지: 시작·끝 event가 여는·닫는 괄호입니다.
    fn is_flow(&self, located: &Located) -> bool {
        let (Located::Sequence { start, end, .. } | Located::Mapping { start, end, .. }) = located
        else {
            return false;
        };
        matches!(
            (self.char_at(*start), self.char_at(*end)),
            (Some('{'), Some('}')) | (Some('['), Some(']'))
        )
    }

    /// 항목의 마지막 값이 여러 줄에 걸칠 수 있는 스칼라면 그 마지막 줄(`limit`까지): block scalar(`|`, `>`)는
    /// [`Lines::block_scalar_end`], 따옴표 문자열은 닫는 따옴표 줄입니다. 그 밖의 스칼라는 `None`입니다(plain 스칼라의
    /// 이어진 줄은 `#`로 시작할 수 없어 마지막 내용 줄 판정으로 충분합니다).
    fn scalar_end(&self, item: &Located, limit: usize) -> Option<usize> {
        let (at, key) = last_scalar(item)?;
        if let Some(end) = self.block_scalar_end(at, key, limit) {
            return Some(end);
        }
        match self.char_at(at)? {
            quote @ ('"' | '\'') => self.quoted_end(at, quote, limit),
            _ => None,
        }
    }

    /// `at`의 스칼라가 block scalar(`|`, `>`)면 그 내용의 마지막 줄(`limit`까지). 표시는 mapping 값이면 키 줄부터 첫 내용
    /// 줄 앞까지에서 주석을 뗀 마지막 공백 아닌 줄(키 줄이나 그 다음 줄), 항목이면 위의 첫 공백 아닌 줄 끝에 있습니다.
    /// 위치 tree의 block scalar 위치는 첫 내용 줄의 내용 시작 열이라 그 열 - 1이 내용 들여쓰기입니다. 표시가 없으면 첫 내용
    /// 줄의 들여쓰기이고, 명시 표시 `|N`이면 부모 + N입니다(scanner가 그 열에서 내용을 시작하고 남은 공백은 내용으로 둠).
    /// 내용은 그 들여쓰기 이상인 줄과 빈 줄이 이어지는 동안이고, 그 안의 `#`로 시작하는 줄은 주석이 아니라 내용입니다.
    /// 그보다 덜 들여쓴 줄은 주석이거나 다음 token입니다. 내용이 없으면(위치가 부모보다 들여쓰지 않은 다음 줄) 표시
    /// 줄입니다.
    fn block_scalar_end(&self, at: Position, key: Option<Position>, limit: usize) -> Option<usize> {
        let header = match key {
            Some(key) => (key.line..at.line)
                .rev()
                .find(|line| !strip_comment(self.line(*line)).trim().is_empty())?,
            None => (1..at.line)
                .rev()
                .find(|line| !self.line(*line).trim().is_empty())?,
        };
        if header >= at.line {
            return None;
        }
        let indicator = strip_comment(self.line(header))
            .split_whitespace()
            .next_back()?;
        let mut chars = indicator.chars();
        if !(matches!(chars.next(), Some('|' | '>'))
            && chars.all(|c| c == '+' || c == '-' || c.is_ascii_digit()))
        {
            return None;
        }
        let parent_indent = match key {
            Some(key) => key.col.saturating_sub(1),
            None => indent(self.line(header)),
        };
        let content_indent = at.col.saturating_sub(1);
        if content_indent <= parent_indent {
            return Some(header);
        }
        let mut end = header;
        for line in header + 1..=limit {
            let text = self.line(line);
            if text.trim().is_empty() {
                continue;
            }
            if indent(text) < content_indent {
                break;
            }
            end = line;
        }
        Some(end)
    }

    /// `at`에서 여는 따옴표 문자열(`quote`)의 닫는 따옴표 줄(`limit`까지). 큰따옴표 안의 `\`는 다음 문자를 escape하고,
    /// 작은따옴표 안의 `''`는 따옴표 하나입니다. `limit`까지 닫히지 않으면 `None`입니다.
    fn quoted_end(&self, at: Position, quote: char, limit: usize) -> Option<usize> {
        let mut escaped = false;
        let mut pending_single = false;
        for line in at.line..=limit {
            let text = self.line(line);
            let skip = if line == at.line { at.col } else { 0 };
            for c in text.chars().skip(skip) {
                if quote == '"' {
                    if escaped {
                        escaped = false;
                    } else if c == '\\' {
                        escaped = true;
                    } else if c == '"' {
                        return Some(line);
                    }
                } else if pending_single {
                    pending_single = false;
                    if c != '\'' {
                        return Some(line);
                    }
                } else if c == '\'' {
                    pending_single = true;
                }
            }
            // 큰따옴표 줄 끝의 `\`는 줄바꿈을 escape합니다. 작은따옴표가 줄 끝에서 닫혔으면 그 줄입니다.
            escaped = false;
            if pending_single {
                return Some(line);
            }
        }
        None
    }

    /// `at` 앞(같은 줄)이 공백뿐인지.
    fn only_space_before(&self, at: Position) -> bool {
        self.line(at.line)
            .chars()
            .take(at.col.saturating_sub(1))
            .all(char::is_whitespace)
    }

    /// `from` 줄부터 위로 `floor` 줄까지에서 마지막 내용 줄. 없으면 `floor`.
    fn last_content(&self, from: usize, floor: usize) -> usize {
        (floor..=from.max(floor))
            .rev()
            .find(|line| !self.is_blank(*line))
            .unwrap_or(floor)
    }

    /// 첫 내용 `first` 앞에 공백·빈 줄·주석 줄만 두고 있는 block sequence 항목 표시 `-`의 위치.
    fn dash_before(&self, first: Position) -> Option<Position> {
        let before: Vec<char> = self
            .line(first.line)
            .chars()
            .take(first.col.saturating_sub(1))
            .collect();
        if let Some(index) = before.iter().rposition(|c| !c.is_whitespace()) {
            return (before[index] == '-').then_some(Position {
                line: first.line,
                col: index + 1,
            });
        }
        for line in (1..first.line).rev() {
            if self.is_blank(line) {
                continue;
            }
            let text = self.line(line);
            let content = strip_comment(text);
            if content.trim() != "-" {
                return None;
            }
            let col = content.chars().position(|c| c == '-').map(|i| i + 1)?;
            return Some(Position { line, col });
        }
        None
    }

    /// sequence 항목의 시작: `-`가 있으면 그 위치, 없으면 첫 내용.
    fn item_start(&self, item: &Located) -> Position {
        let first = item.first();
        self.dash_before(first).unwrap_or(first)
    }

    /// sequence 항목의 (시작 줄, 끝 줄).
    fn item_lines(&self, item: &Located) -> (usize, usize) {
        let start = self.item_start(item).line;
        let end = match item.end() {
            // flow collection의 끝 event는 닫는 괄호라 그 줄이 끝입니다(괄호만 있는 줄이어도).
            Some(boundary) if self.is_flow(item) => boundary.line,
            // block collection의 끝 event는 다음 token이라 그 앞의 마지막 내용 줄이 끝입니다.
            Some(boundary) if self.only_space_before(boundary) => {
                let limit = boundary.line.saturating_sub(1);
                let content = self.last_content(limit, start);
                self.scalar_end(item, limit)
                    .map_or(content, |scalar| content.max(scalar))
            }
            Some(boundary) => boundary.line,
            None => item.first().line,
        };
        (start, end.max(start))
    }
}

/// 줄 앞 공백 수(YAML 들여쓰기).
fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// 값 tree에서 문서 순서로 마지막 스칼라(키 포함)의 위치와, mapping 값이면 그 키 위치.
fn last_scalar(located: &Located) -> Option<(Position, Option<Position>)> {
    match located {
        Located::Scalar(at) => Some((*at, None)),
        Located::Sequence { items, .. } => items.iter().rev().find_map(last_scalar),
        Located::Mapping { entries, .. } => entries.last().map(|(key, value)| match value {
            Located::Scalar(at) => (*at, Some(*key)),
            other => last_scalar(other).unwrap_or((*key, None)),
        }),
    }
}

/// 줄에서 주석(`#` 앞이 줄 시작이거나 공백)을 뗍니다.
fn strip_comment(line: &str) -> &str {
    let mut previous = None;
    for (index, c) in line.char_indices() {
        if c == '#' && previous.is_none_or(char::is_whitespace) {
            return &line[..index];
        }
        previous = Some(c);
    }
    line
}

fn mapping_entry<'v, 'l>(
    value: &'v YamlValue,
    located: &'l Located,
    key: &str,
) -> Option<(Position, &'v YamlValue, &'l Located)> {
    let (YamlValue::Mapping(pairs), Located::Mapping { entries, .. }) = (value, located) else {
        return None;
    };
    let index = pairs.iter().position(|(k, _)| k.as_scalar() == Some(key))?;
    let (key_at, child) = entries.get(index)?;
    Some((*key_at, &pairs[index].1, child))
}

fn sequence_item<'v, 'l>(
    value: &'v YamlValue,
    located: &'l Located,
    index: usize,
) -> Option<(&'v YamlValue, &'l Located)> {
    let (YamlValue::Sequence(items), Located::Sequence { items: at, .. }) = (value, located) else {
        return None;
    };
    Some((items.get(index)?, at.get(index)?))
}

/// `text`의 최상위 `nodes` 목록에서 node 항목의 줄 범위를 찾습니다. `$ref` 항목과 id를 StableId로 읽을 수 없는 항목은
/// 건너뜁니다. 제한 YAML로 읽을 수 없는 텍스트는 빈 목록입니다(그 파일은 reader가 거부합니다).
pub fn node_spans(file: &str, text: &str) -> Vec<(StableId, SourceSpan)> {
    let Ok((value, located)) = load_restricted_located(text) else {
        return Vec::new();
    };
    let Some((_, nodes, nodes_at)) = mapping_entry(&value, &located, "nodes") else {
        return Vec::new();
    };
    let (YamlValue::Sequence(items), Located::Sequence { items: at, .. }) = (nodes, nodes_at)
    else {
        return Vec::new();
    };
    let lines = Lines::new(text);
    let mut out = Vec::new();
    for (item, item_at) in items.iter().zip(at) {
        if item.get("$ref").is_some() {
            continue;
        }
        let Some(id) = item
            .get("id")
            .and_then(YamlValue::as_scalar)
            .and_then(|id| id.parse::<StableId>().ok())
        else {
            continue;
        };
        let (start, end) = lines.item_lines(item_at);
        out.push((
            id,
            SourceSpan {
                file: file.to_owned(),
                start_line: u32::try_from(start).unwrap_or(u32::MAX),
                end_line: u32::try_from(end).unwrap_or(u32::MAX),
            },
        ));
    }
    out
}

/// writer가 쓴 canonical 텍스트 전용의 빠른 [`node_spans`](모듈 문서). 손으로 고친 파일에는 쓰지 않습니다.
pub(crate) fn canonical_node_spans(file: &str, text: &str) -> Vec<(StableId, SourceSpan)> {
    let lines: Vec<&str> = text.lines().collect();
    let Some(start) = lines.iter().position(|line| *line == "nodes:") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut index = start + 1;
    while index < lines.len() {
        let line = lines[index];
        if !line.starts_with("  ") {
            break;
        }
        if line != "  -" {
            index += 1;
            continue;
        }
        let begin = index;
        let mut end = index;
        index += 1;
        while index < lines.len() && lines[index].starts_with("    ") && lines[index] != "  -" {
            end = index;
            index += 1;
        }
        let id = lines
            .get(begin + 1)
            .and_then(|line| line.strip_prefix("    id: \""))
            .and_then(|rest| rest.strip_suffix('"'))
            .and_then(|id| id.parse::<StableId>().ok());
        if let Some(id) = id {
            out.push((
                id,
                SourceSpan {
                    file: file.to_owned(),
                    start_line: begin as u32 + 1,
                    end_line: end as u32 + 1,
                },
            ));
        }
    }
    out
}

/// 원본 안 한 곳으로 가는 길의 한 단계.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step<'a> {
    /// mapping 키.
    Key(&'a str),
    /// sequence 항목 번호(0부터).
    Index(usize),
}

/// `steps`를 따라가 닿은 값과 그 위치, 끝까지 닿았는지. 길이 끊기면 마지막으로 닿은 곳입니다. 한 단계도 따라가지
/// 못했으면(파일 최상위) 위치는 `None`입니다. 파일 전체는 줄 하나로 가리킬 수 없기 때문입니다.
fn walk<'v, 'l>(
    lines: &Lines<'_>,
    value: &'v YamlValue,
    located: &'l Located,
    steps: &[Step<'_>],
) -> (Option<Position>, &'v YamlValue, &'l Located, bool) {
    let (mut at, mut value, mut located) = (None, value, located);
    for step in steps {
        let next = match step {
            Step::Key(key) => mapping_entry(value, located, key),
            Step::Index(index) => sequence_item(value, located, *index)
                .map(|(item, item_at)| (lines.item_start(item_at), item, item_at)),
        };
        let Some((next_at, next_value, next_located)) = next else {
            return (at, value, located, false);
        };
        (at, value, located) = (Some(next_at), next_value, next_located);
    }
    (at, value, located, true)
}

/// `text`에서 `steps`가 가리키는 곳의 위치. 키는 키 위치, 항목은 `-` 위치입니다. 길이 중간에 끊기면 마지막으로 닿은
/// 곳입니다. 첫 단계도 닿지 못했거나(`steps`가 비었을 때 포함) 제한 YAML로 읽을 수 없으면 `None`(파일만)입니다.
pub(crate) fn locate(text: &str, steps: &[Step<'_>]) -> Option<Position> {
    let (value, located) = load_restricted_located(text).ok()?;
    let lines = Lines::new(text);
    walk(&lines, &value, &located, steps).0
}

/// Git 병합 충돌 표시가 있는 첫 줄의 위치(열 1). 표시는 줄 맨 앞의 `<<<<<<<`, `|||||||`, `>>>>>>>`(뒤가 줄 끝이나
/// 공백)와 `=======`(줄 전체)입니다. 텍스트 원본에서 이런 줄은 최상위 키 자리라 정상 원본에는 나올 수 없습니다.
pub(crate) fn conflict_marker(text: &str) -> Option<Position> {
    Lines::new(text)
        .0
        .iter()
        .enumerate()
        .find_map(|(index, line)| {
            let line = line.strip_suffix('\r').unwrap_or(line);
            let marker = ["<<<<<<<", "|||||||", ">>>>>>>"].iter().any(|marker| {
                line.strip_prefix(marker)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
            }) || line == "=======";
            marker.then_some(Position {
                line: index + 1,
                col: 1,
            })
        })
}

/// 모르는 키 `key` 오류의 위치. 오류는 `steps`가 가리키는 값이나 그 안쪽 mapping에서 났습니다. `allowed`는 그 값
/// (mapping)의 직접 키로 허용된 이름이고, 모르면 `None`입니다. 오류에는 키가 속한 mapping이 없으므로 다음처럼
/// 고릅니다(ADR-0149 결정 5).
///
/// - 직접 키 `key`가 있고 `allowed`에 없으면 그 키입니다. 그 줄이 실제로 모르는 키입니다.
/// - 직접 키가 허용된 이름이거나 없으면, 더 안쪽에서 `key`가 정확히 한 번 나올 때 그 키입니다.
/// - `allowed`를 모르는데 직접 키와 안쪽 키가 함께 있거나, 안쪽에서 여러 번 나오면 고르지 않습니다(`None`). 같은 이름의
///   정상 키 줄을 오류 위치로 내지 않으려는 것입니다.
pub(crate) fn locate_unknown_key(
    text: &str,
    steps: &[Step<'_>],
    key: &str,
    allowed: Option<&[&str]>,
) -> Option<Position> {
    fn collect(value: &YamlValue, located: &Located, key: &str, out: &mut Vec<Position>) {
        match (value, located) {
            (YamlValue::Mapping(pairs), Located::Mapping { entries, .. }) => {
                for ((k, v), (key_at, child)) in pairs.iter().zip(entries) {
                    if k.as_scalar() == Some(key) {
                        out.push(*key_at);
                    }
                    collect(v, child, key, out);
                }
            }
            (YamlValue::Sequence(items), Located::Sequence { items: at, .. }) => {
                for (item, item_at) in items.iter().zip(at) {
                    collect(item, item_at, key, out);
                }
            }
            _ => {}
        }
    }
    let (value, located) = load_restricted_located(text).ok()?;
    let lines = Lines::new(text);
    let (_, value, located, reached) = walk(&lines, &value, &located, steps);
    if !reached {
        return None;
    }
    let direct = mapping_entry(value, located, key).map(|(at, _, _)| at);
    let mut nested = Vec::new();
    match (value, located) {
        (YamlValue::Mapping(pairs), Located::Mapping { entries, .. }) => {
            for ((_, child), (_, child_at)) in pairs.iter().zip(entries) {
                collect(child, child_at, key, &mut nested);
            }
        }
        _ => collect(value, located, key, &mut nested),
    }
    let only_nested = match nested.as_slice() {
        [only] => Some(*only),
        _ => None,
    };
    match (direct, allowed) {
        (Some(at), Some(allowed)) if !allowed.contains(&key) => Some(at),
        (Some(at), None) if nested.is_empty() => Some(at),
        (Some(_), None) => None,
        _ => only_nested,
    }
}
