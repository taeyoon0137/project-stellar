//! node → 파일·줄 범위 표(V.10.10, ADR-0077 결정 6, ADR-0149 결정 3).
//!
//! 디스크 원본은 사람·에이전트·`git merge`가 고친 파일일 수 있습니다. [`node_spans`]는 reader와 같은 제한 loader로
//! 파일을 읽어 최상위 `nodes` 목록 항목의 범위를 loader event 위치로 찾습니다. 그래서 reader가 받아들이는 손 편집
//! (들여쓰기, 따옴표 없는 id, `- id:` 압축 표기, id가 첫 키가 아님, 항목 안 빈 줄·주석, flow 표기)에서도 줄 번호가 그
//! 파일 기준으로 맞습니다.
//!
//! - 항목 시작 줄은 항목 표시 `-`가 있는 줄입니다(`-`와 첫 내용 사이에는 공백·빈 줄·주석만 올 수 있음). `-`가 없는 flow
//!   항목은 첫 내용 줄입니다.
//! - 항목 끝 줄은 다음 항목(또는 목록 다음 token) 앞의 마지막 내용 줄입니다. 빈 줄과 주석만 있는 줄은 넣지 않습니다.
//!
//! [`canonical_node_spans`]는 writer가 방금 쓴 텍스트 전용의 빠른 줄 스캔입니다. canonical writer는 항목을 `  -` 한 줄로
//! 시작하고 첫 키 `    id: "<StableId>"`를 쓰며 문자열을 한 줄로 escape하므로, 같은 텍스트에서 [`node_spans`]와 같은
//! 결과를 냅니다. 저장마다 파일을 다시 parse하지 않으려고 둡니다.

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
            // block collection의 끝 event는 다음 token이라 그 앞의 마지막 내용 줄이 끝입니다. flow collection의 끝
            // event는 닫는 괄호입니다.
            Some(boundary) if self.only_space_before(boundary) => {
                self.last_content(boundary.line.saturating_sub(1), start)
            }
            Some(boundary) => boundary.line,
            None => item.first().line,
        };
        (start, end.max(start))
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
}
