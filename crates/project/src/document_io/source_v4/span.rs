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
//!   flow 항목은 닫는 괄호 줄이고, 마지막 값이 block scalar(`|`, `>`)면 `#`로 시작하는 내용 줄도 넣습니다.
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

    /// 항목의 마지막 값이 block scalar(`|`, `>`)면 그 내용의 마지막 줄(`limit`까지). 내용은 부모(키 또는 표시가 있는
    /// 줄)보다 더 들여쓴 줄과 빈 줄이 이어지는 동안이고, 그 안의 `#`로 시작하는 줄은 주석이 아니라 내용입니다.
    fn block_scalar_end(&self, item: &Located, limit: usize) -> Option<usize> {
        let (at, key) = last_scalar(item)?;
        // 위치 tree의 block scalar 위치는 첫 내용 줄입니다. 표시는 그 위의 첫 공백 아닌 줄 끝에 있습니다.
        let header = (1..at.line)
            .rev()
            .find(|line| !self.line(*line).trim().is_empty())?;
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
        let mut end = header;
        for line in header + 1..=limit {
            let text = self.line(line);
            if text.trim().is_empty() {
                continue;
            }
            if indent(text) <= parent_indent {
                break;
            }
            end = line;
        }
        Some(end)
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
                self.block_scalar_end(item, limit)
                    .map_or(content, |block| content.max(block))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u64) -> StableId {
        StableId::new_v7(n, 0, n)
    }

    fn lines_of(text: &str, file: &str) -> Vec<(StableId, u32, u32)> {
        node_spans(file, text)
            .into_iter()
            .map(|(id, span)| {
                assert_eq!(span.file, file);
                (id, span.start_line, span.end_line)
            })
            .collect()
    }

    /// canonical writer 모양의 세 항목(가운데는 `$ref`).
    fn canonical(a: StableId, b: StableId) -> String {
        format!(
            "format: x\nnodes:\n  -\n    id: \"{a}\"\n    kind: frame\n    payload:\n      width: 1px\n  -\n    \"$ref\": \"a/b.stellar.yaml\"\n  -\n    id: \"{b}\"\n    kind: fragment\ntrailer: none\n"
        )
    }

    #[test]
    fn spans_cover_each_node_item_and_skip_refs() {
        let (a, b) = (id(1), id(2));
        let text = canonical(a, b);
        let spans = node_spans("v.stellar.yaml", &text);
        assert_eq!(
            spans,
            vec![
                (
                    a,
                    SourceSpan {
                        file: "v.stellar.yaml".into(),
                        start_line: 3,
                        end_line: 7
                    }
                ),
                (
                    b,
                    SourceSpan {
                        file: "v.stellar.yaml".into(),
                        start_line: 10,
                        end_line: 12
                    }
                ),
            ]
        );
        assert_eq!(canonical_node_spans("v.stellar.yaml", &text), spans);
        assert!(node_spans("x", "nodes: []\n").is_empty());
        assert!(node_spans("x", "nodes: [unclosed\n").is_empty());
    }

    #[test]
    fn hand_edited_items_keep_their_lines() {
        // ADR-0149 결정 3. 고치기 전 줄 스캐너는 (a)·(b)에서 node를 찾지 못했고, (c)에서 앞 node를 빈 줄에서
        // 자르고 뒤 node를 모두 놓쳤습니다.
        let (a, b, c) = (id(1), id(2), id(3));
        // (a) 따옴표 없는 id.
        let text = format!(
            "nodes:\n  -\n    id: \"{a}\"\n    kind: frame\n  -\n    id: {b}\n    kind: frame\n"
        );
        assert_eq!(lines_of(&text, "f"), vec![(a, 2, 4), (b, 5, 7)]);
        // (b) `- id:` 압축 표기.
        let text = format!(
            "nodes:\n  -\n    id: \"{a}\"\n    kind: frame\n  - id: \"{b}\"\n    kind: frame\n"
        );
        assert_eq!(lines_of(&text, "f"), vec![(a, 2, 4), (b, 5, 6)]);
        // (c) 항목 안 빈 줄.
        let text = format!(
            "nodes:\n  -\n    id: \"{a}\"\n\n    kind: frame\n  -\n    id: \"{b}\"\n    kind: frame\n  -\n    id: \"{c}\"\n"
        );
        assert_eq!(lines_of(&text, "f"), vec![(a, 2, 5), (b, 6, 8), (c, 9, 10)]);
        // id가 첫 키가 아니고, 들여쓰기가 다르고, 항목 사이에 빈 줄·주석이 있음.
        let text = format!(
            "# 머리\nnodes:\n- kind: frame\n  id: '{a}'\n  payload:\n    width: 1px\n\n# 다음 node\n-   # 표시 뒤 주석\n  \"id\": \"{b}\"\nview: none\n"
        );
        assert_eq!(lines_of(&text, "f"), vec![(a, 3, 6), (b, 9, 10)]);
        // flow 표기.
        let text = format!("nodes: [{{id: \"{a}\"}},\n  {{id: \"{b}\",\n   kind: frame}}]\n");
        assert_eq!(lines_of(&text, "f"), vec![(a, 1, 1), (b, 2, 3)]);
        // 닫는 괄호만 있는 줄도 flow 항목의 끝입니다. 고치기 전에는 그 줄을 빼 한 줄 짧았습니다.
        let text = format!(
            "nodes:\n  - {{\n    id: \"{a}\",\n    kind: frame\n    }}\n  - {{id: \"{b}\"\n    }}\nview: none\n"
        );
        assert_eq!(lines_of(&text, "f"), vec![(a, 2, 5), (b, 6, 7)]);
        // 마지막 값이 block scalar면 `#`로 시작하는 내용 줄도 넣고, 그보다 덜 들여쓴 주석 줄은 뺍니다.
        let text = format!(
            "nodes:\n  -\n    id: \"{a}\"\n    display_name: |\n      제목\n\n      # 내용\n    # 주석\n  -\n    id: \"{b}\"\n    display_name: >-\n      # 내용\n"
        );
        assert_eq!(lines_of(&text, "f"), vec![(a, 2, 7), (b, 9, 12)]);
        // 맨 앞 BOM과 CRLF 줄바꿈, 끝 줄바꿈 없음.
        let text = format!("\u{feff}nodes:\r\n  -\r\n    id: \"{a}\"\r\n    kind: frame");
        assert_eq!(lines_of(&text, "f"), vec![(a, 2, 4)]);
    }

    #[test]
    fn canonical_scan_matches_the_event_scan_on_writer_output() {
        let text = canonical(id(7), id(9));
        assert_eq!(
            canonical_node_spans("p.stellar.yaml", &text),
            node_spans("p.stellar.yaml", &text)
        );
    }

    #[test]
    fn locate_finds_keys_and_items() {
        let (a, b) = (id(1), id(2));
        let text = format!(
            "format: x\nnodes:\n  -\n    id: \"{a}\"\n    payload:\n      width: 1px\n      colour: red\n  - id: \"{b}\"\n    colour: blue\n"
        );
        let at = |line, col| Some(Position { line, col });
        assert_eq!(locate(&text, &[Step::Key("format")]), at(1, 1));
        assert_eq!(
            locate(&text, &[Step::Key("nodes"), Step::Index(0)]),
            at(3, 3)
        );
        assert_eq!(
            locate(&text, &[Step::Key("nodes"), Step::Index(1)]),
            at(8, 3)
        );
        // 길이 끊기면 마지막으로 닿은 곳.
        assert_eq!(
            locate(&text, &[Step::Key("nodes"), Step::Index(5)]),
            at(2, 1)
        );
        // 첫 단계도 닿지 못하면 파일만입니다. 고치기 전에는 파일 첫 줄(1:1)을 냈습니다.
        assert_eq!(locate(&text, &[]), None);
        assert_eq!(locate(&text, &[Step::Key("missing")]), None);
        assert_eq!(locate("x", &[]), None);
        assert_eq!(locate("a: [", &[Step::Key("a")]), None);

        let unknown =
            |steps: &[Step<'_>], key, allowed| locate_unknown_key(&text, steps, key, allowed);
        let item = |index| [Step::Key("nodes"), Step::Index(index)];
        assert_eq!(unknown(&item(0), "colour", None), at(7, 7));
        assert_eq!(unknown(&item(1), "colour", None), at(9, 5));
        // 파일 전체에서는 두 번 나오므로 고르지 않습니다.
        assert_eq!(unknown(&[], "colour", None), None);
        assert_eq!(unknown(&item(5), "colour", None), None);
    }

    #[test]
    fn unknown_keys_never_point_at_a_valid_key_of_the_same_name() {
        // 검토 지적: payload 안의 잘못된 `display_name`·`id`·`kind`가 node의 정상 키 줄을 가리켰습니다.
        let text = format!(
            "nodes:\n  -\n    id: \"{}\"\n    display_name: n\n    kind: frame\n    payload:\n      display_name: x\n      width: 1px\n    width: 2px\n",
            id(1)
        );
        let at = |line, col| Some(Position { line, col });
        let item = [Step::Key("nodes"), Step::Index(0)];
        let node_keys: &[&str] = &["id", "display_name", "kind", "payload"];
        let unknown = |key, allowed| locate_unknown_key(&text, &item, key, allowed);
        // 직접 키가 허용된 이름이면 안쪽 키입니다.
        assert_eq!(unknown("display_name", Some(node_keys)), at(7, 7));
        // 직접 키가 허용되지 않은 이름이면 그 직접 키입니다(안쪽 payload의 정상 `width`가 아님).
        assert_eq!(unknown("width", Some(node_keys)), at(9, 5));
        // 허용 목록을 모르면 직접 키와 안쪽 키가 함께 있을 때 고르지 않습니다.
        assert_eq!(unknown("display_name", None), None);
        assert_eq!(unknown("width", None), None);
        // 직접 키만 있거나 안쪽에 한 번만 있으면 그곳입니다.
        assert_eq!(unknown("kind", None), at(5, 5));
        assert_eq!(unknown("kind", Some(&["id"])), at(5, 5));
        // 직접 키가 허용됐는데 안쪽에 없으면(오류와 맞지 않음) 고르지 않습니다.
        assert_eq!(unknown("id", Some(node_keys)), None);
    }

    #[test]
    fn conflict_markers_are_found_at_the_marker_line() {
        let text = "a: 1\n<<<<<<< HEAD\nb: 2\n=======\nb: 3\n>>>>>>> topic\n";
        assert_eq!(conflict_marker(text), Some(Position { line: 2, col: 1 }));
        let diff3 = "a: 1\n||||||| base\n";
        assert_eq!(conflict_marker(diff3), Some(Position { line: 2, col: 1 }));
        assert_eq!(
            conflict_marker("\u{feff}a: 1\r\n=======\r\n"),
            Some(Position { line: 2, col: 1 })
        );
        // 들여쓴 줄, 더 긴 줄, 값 안의 같은 글자는 표시가 아닙니다.
        for text in [
            "a: 1\n  <<<<<<< x\n",
            "a: 1\n========\n",
            "a: \"<<<<<<< x\"\n",
            "a: 1\n<<<<<<<<\n",
        ] {
            assert_eq!(conflict_marker(text), None, "{text:?}");
        }
    }
}
