//! shaping 결과의 줄 나누기 (X.10.1).
//!
//! [`break_lines`]는 [`ShapedParagraph`]의 원자 segment(shaping cluster)를 줄바꿈 기회(X.9.4)와 너비
//! 제약에 맞춰 줄로 나눕니다.
//!
//! - **cluster 보존**: 줄 경계는 segment 경계에서만 생깁니다. segment 안에 있는 줄바꿈 기회(예:
//!   ligature 안)는 쓰지 않습니다.
//! - **greedy**: 줄에 들어가는 마지막 기회에서 끊습니다. 줄 끝 hanging 공백은 폭에 넣지 않습니다(CSS
//!   `white-space: normal`). 강제 줄바꿈(Mandatory)은 항상 줄을 끝냅니다.
//! - **긴 단어**: 기회 하나 사이 구간이 너비보다 넓으면 segment 경계에서 비상 줄바꿈합니다(CSS
//!   `overflow-wrap: break-word`). 줄에는 항상 segment가 하나 이상 들어가므로 너비가 아주 좁아도 무한
//!   반복이 없습니다.
//! - [`WrapMode::NoWrap`] 또는 너비 없음: 강제 줄바꿈에서만 나눕니다.
//!
//! 계산은 정수 subpixel 합이라 결정론적입니다.

use std::ops::Range;

use crate::line_break::{BreakKind, BreakOpportunity};
use crate::paragraph::{ShapedParagraph, TextLayoutError};
use crate::units::TextUnit;

/// 줄바꿈 방식(문서 `WrappingMode`, VI.7.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WrapMode {
    /// 너비에서 줄바꿈.
    #[default]
    Wrap,
    /// 강제 줄바꿈에서만.
    NoWrap,
}

/// 줄 하나.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LineBreak {
    /// paragraph byte 범위.
    pub range: Range<usize>,
    /// 줄 폭(끝 hanging 공백 제외).
    pub width: TextUnit,
    /// 끝 hanging 공백 폭.
    pub trailing_whitespace: TextUnit,
    /// 강제 줄바꿈(텍스트 끝 제외)으로 끝났는지.
    pub hard_break: bool,
}

/// 줄을 나눕니다 (X.10.1). `breaks`는 같은 텍스트의 줄바꿈 기회(X.9.4)입니다.
pub fn break_lines(
    paragraph: &ShapedParagraph,
    breaks: &[BreakOpportunity],
    max_width: Option<TextUnit>,
    wrap: WrapMode,
) -> Result<Vec<LineBreak>, TextLayoutError> {
    if max_width.is_some_and(|w| w < TextUnit::ZERO) {
        return Err(TextLayoutError::NegativeWidth);
    }
    let segments = paragraph.segments();
    let text_len = paragraph.text().len();
    if segments.is_empty() {
        return Ok(vec![LineBreak {
            range: 0..0,
            width: TextUnit::ZERO,
            trailing_whitespace: TextUnit::ZERO,
            hard_break: false,
        }]);
    }
    let limit = match (wrap, max_width) {
        (WrapMode::Wrap, Some(width)) => Some(i64::from(width.raw())),
        _ => None,
    };
    // segment 경계에 놓인 기회만 씁니다. offset → segment index(그 앞에서 끊음).
    let mut candidates: Vec<(usize, BreakKind)> = Vec::new();
    for b in breaks {
        let index = if b.offset >= text_len {
            segments.len()
        } else {
            match segments.binary_search_by_key(&b.offset, |s| s.range.start) {
                Ok(index) => index,
                Err(_) => continue,
            }
        };
        if index == 0 {
            continue;
        }
        match candidates.last_mut() {
            Some(last) if last.0 == index => {
                if b.kind == BreakKind::Mandatory {
                    last.1 = BreakKind::Mandatory;
                }
            }
            _ => candidates.push((index, b.kind)),
        }
    }
    if candidates.last().map(|c| c.0) != Some(segments.len()) {
        candidates.push((segments.len(), BreakKind::Mandatory));
    }

    let measure = Measure::new(paragraph);
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut cursor = 0usize; // candidates index
    while start < segments.len() {
        let mut last_fit: Option<(usize, BreakKind)> = None;
        let mut chosen: Option<(usize, bool)> = None;
        while cursor < candidates.len() {
            let (end, kind) = candidates[cursor];
            if end <= start {
                cursor += 1;
                continue;
            }
            let (width, _) = measure.span(start, end);
            let fits = limit.is_none_or(|l| width <= l);
            if fits {
                last_fit = Some((end, kind));
                cursor += 1;
                if kind == BreakKind::Mandatory {
                    chosen = Some((end, end != segments.len()));
                    break;
                }
                continue;
            }
            chosen = Some(match last_fit {
                Some((fit_end, fit_kind)) => (
                    fit_end,
                    fit_kind == BreakKind::Mandatory && fit_end != segments.len(),
                ),
                None => (
                    measure.emergency_end(start, end, limit.unwrap_or(i64::MAX)),
                    false,
                ),
            });
            break;
        }
        let (end, hard_break) = match chosen
            .or(last_fit.map(|(e, k)| (e, k == BreakKind::Mandatory && e != segments.len())))
        {
            Some(choice) => choice,
            None => (segments.len(), false),
        };
        let (width, trailing) = measure.span(start, end);
        lines.push(LineBreak {
            range: segments[start].range.start..segments[end - 1].range.end,
            width: TextUnit::from_i64(width)?,
            trailing_whitespace: TextUnit::from_i64(trailing)?,
            hard_break,
        });
        start = end;
    }
    Ok(lines)
}

/// segment 구간 폭을 O(1)로 재는 prefix 합.
struct Measure {
    /// `prefix[i]` = segment `[0, i)` advance 합.
    prefix: Vec<i64>,
    /// `content_end[i]` = `[0, i)` 안 마지막 비공백 segment 다음 index(없으면 0).
    content_end: Vec<usize>,
}

impl Measure {
    fn new(paragraph: &ShapedParagraph) -> Measure {
        let segments = paragraph.segments();
        let mut prefix = Vec::with_capacity(segments.len() + 1);
        let mut content_end = Vec::with_capacity(segments.len() + 1);
        prefix.push(0i64);
        content_end.push(0usize);
        for (i, segment) in segments.iter().enumerate() {
            prefix.push(prefix[i] + i64::from(segment.advance.raw()));
            content_end.push(if segment.is_whitespace {
                content_end[i]
            } else {
                i + 1
            });
        }
        Measure {
            prefix,
            content_end,
        }
    }

    /// segment `[start, end)`의 (끝 공백 제외 폭, 끝 공백 폭).
    fn span(&self, start: usize, end: usize) -> (i64, i64) {
        let content = self.content_end[end].max(start);
        (
            self.prefix[content] - self.prefix[start],
            self.prefix[end] - self.prefix[content],
        )
    }

    /// 기회 사이 구간이 너무 넓을 때 너비에 들어가는 만큼(최소 segment 하나) 끊을 segment index.
    fn emergency_end(&self, start: usize, end: usize, limit: i64) -> usize {
        let mut fit = start + 1;
        for candidate in start + 2..=end {
            if self.span(start, candidate).0 <= limit {
                fit = candidate;
            } else {
                break;
            }
        }
        fit
    }
}
