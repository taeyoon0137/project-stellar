//! 증분 텍스트 레이아웃 (X.10.6).
//!
//! [`IncrementalTextLayout`]은 paragraph마다 shaping 결과와 줄 레이아웃 결과를 X.10.5 key로 cache합니다.
//! 텍스트 일부를 편집하면 내용·style이 바뀐 paragraph만 다시 shaping·줄 나누기를 하고, 바뀌지 않은
//! paragraph는 cache 결과를 재사용합니다. 그 뒤 모든 줄의 위치(y·정렬)만 다시 계산합니다(X.10.2
//! `compose_text`, glyph 수에 비례하는 저비용 단계). paragraph 내용으로 key를 만들므로 paragraph가 삽입·
//! 삭제되어 index가 밀려도 내용이 같은 paragraph는 재사용됩니다.
//!
//! cache 항목은 key가 hash로만 요약한 원본 입력 전체(paragraph 텍스트·span·기준 방향, paragraph가 쓰는
//! style의 글꼴 크기·feature·variation·fallback chain 항목·사용 가능 handle, 줄 레이아웃은 paragraph 속성·
//! 줄바꿈 옵션까지)를 검증 값으로 보관해 hash 충돌로 다른 결과를 쓰지 않습니다. 레이아웃이 끝나면 이번 요청에
//! 쓰지 않은 항목을 지워 메모리를 문서 크기로 제한합니다.
//!
//! [`affected_paragraphs`]는 편집 범위가 바꾸는 paragraph 구간을 계산하는 helper입니다(문서 모델 편집
//! helper VI.7.5가 바꾼 범위를 layout 무효화 범위로 옮길 때 사용).

use std::collections::BTreeSet;
use std::ops::Range;

use crate::bidi::BaseDirection;
use crate::cache::{
    loaded_handles, paragraph_styles, style_at, LayoutCache, LineLayoutCacheKey, ShapingCacheKey,
    TargetProfileKey,
};
use crate::fallback::FontFallbackChain;
use crate::font_runs::{FaceSource, ShapingStyle};
use crate::itemize::StyleSpan;
use crate::line_break::{line_break_opportunities, LineBreakOptions};
use crate::paragraph::{
    shape_paragraph, ParagraphInput, ShapedParagraph, TextLayoutError, TextStyleSpec,
};
use crate::registry::FontHandle;
use crate::text_layout::{
    compose_text, lay_out_paragraph, ParagraphLayoutStyle, ParagraphLines, TextBox, TextLayout,
};
use crate::units::{FontSize, TextUnit};

/// paragraph 하나의 입력.
#[derive(Debug, Clone, Copy)]
pub struct ParagraphSpec<'a> {
    /// paragraph 텍스트(`'\n'` 없음).
    pub text: &'a str,
    /// paragraph 안 style span.
    pub spans: &'a [StyleSpan],
    /// 기준 방향.
    pub base_direction: BaseDirection,
    /// paragraph 레이아웃 속성.
    pub style: ParagraphLayoutStyle,
    /// 문단 root inline box style([`ParagraphInput::strut_style`], IX.11.12).
    pub strut_style: Option<u32>,
}

/// 레이아웃 요청.
#[derive(Debug, Clone, Copy)]
pub struct LayoutRequest<'a> {
    /// paragraph(순서대로).
    pub paragraphs: &'a [ParagraphSpec<'a>],
    /// style 표.
    pub styles: &'a [TextStyleSpec<'a>],
    /// 줄바꿈 옵션(locale 포함).
    pub line_break: &'a LineBreakOptions,
    /// target profile.
    pub target_profile: TargetProfileKey,
    /// 너비 제약.
    pub max_width: Option<TextUnit>,
    /// paragraph 간격.
    pub paragraph_spacing: TextUnit,
    /// text box.
    pub text_box: TextBox,
}

/// 이번 레이아웃에서 다시 계산한 paragraph index.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LayoutReport {
    /// 다시 shaping한 paragraph.
    pub reshaped: Vec<usize>,
    /// 줄을 다시 나눈 paragraph.
    pub relaid: Vec<usize>,
}

/// shaping cache 검증 값: key가 hash로만 요약한 원본 입력 전체. key가 같아도(hash 충돌) 이 값이 다르면
/// miss입니다. locale·target profile은 key에 원본 그대로 있어 key 비교로 충분합니다.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ShapingCheck {
    text: String,
    spans: Vec<StyleSpan>,
    base: BaseDirection,
    strut: Option<u32>,
    /// paragraph가 쓰는 style([`paragraph_styles`])의 원본 값(index 오름차순).
    styles: Vec<StyleCheck>,
}

/// style 하나의 원본 값. style 표에 없는 index는 `value`가 `None`입니다.
#[derive(Debug, Clone, PartialEq, Eq)]
struct StyleCheck {
    index: u32,
    value: Option<StyleValue>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StyleValue {
    font_size: FontSize,
    shaping: ShapingStyle,
    letter_spacing: stellar_core_types::typography::LetterSpacing,
    /// fallback chain 항목(file hash·face index·axes).
    chain: FontFallbackChain,
    /// 항목별 사용 가능한(registry에 있고 로드된) handle. 결과 run이 handle을 담으므로 사용 가능 여부와 함께
    /// handle 정체성도 비교합니다.
    loaded: Vec<Option<FontHandle>>,
}

/// 줄 레이아웃 cache 검증 값: shaping 입력과 줄 key가 hash로만 요약한 paragraph 속성·줄바꿈 옵션 원본. 너비
/// 제약은 key에 원본 그대로 있습니다.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LineCheck {
    shaping: ShapingCheck,
    style: ParagraphLayoutStyle,
    line_break: LineBreakOptions,
}

impl ShapingCheck {
    fn new<S: FaceSource + ?Sized>(
        input: &ParagraphInput<'_>,
        styles: &[TextStyleSpec<'_>],
        faces: &S,
    ) -> ShapingCheck {
        let styles = paragraph_styles(input, styles.len())
            .into_iter()
            .map(|index| StyleCheck {
                index,
                value: style_at(styles, index).map(|style| StyleValue {
                    font_size: style.font_size,
                    shaping: style.shaping.clone(),
                    letter_spacing: style.letter_spacing,
                    chain: style.chain.chain().clone(),
                    loaded: loaded_handles(style, faces),
                }),
            })
            .collect();
        ShapingCheck {
            text: input.text.to_string(),
            spans: input.spans.to_vec(),
            base: input.base_direction,
            strut: input.strut_style,
            styles,
        }
    }
}

/// 증분 레이아웃 엔진 (X.10.6).
#[derive(Debug, Default)]
pub struct IncrementalTextLayout {
    shaping: LayoutCache<ShapingCacheKey, ShapingCheck, ShapedParagraph>,
    lines: LayoutCache<LineLayoutCacheKey, LineCheck, ParagraphLines>,
    shape_calls: u64,
    line_calls: u64,
}

impl IncrementalTextLayout {
    /// 빈 엔진.
    pub fn new() -> IncrementalTextLayout {
        IncrementalTextLayout::default()
    }

    /// 지금까지 paragraph shaping 횟수.
    pub fn shape_calls(&self) -> u64 {
        self.shape_calls
    }

    /// 지금까지 paragraph 줄 나누기 횟수.
    pub fn line_layout_calls(&self) -> u64 {
        self.line_calls
    }

    /// 요청을 레이아웃합니다. 바뀐 paragraph만 다시 계산합니다.
    pub fn layout<S: FaceSource + ?Sized>(
        &mut self,
        request: &LayoutRequest<'_>,
        faces: &S,
    ) -> Result<(TextLayout, LayoutReport), TextLayoutError> {
        let mut report = LayoutReport::default();
        let mut keys = Vec::with_capacity(request.paragraphs.len());
        for (index, paragraph) in request.paragraphs.iter().enumerate() {
            let input = ParagraphInput {
                text: paragraph.text,
                spans: paragraph.spans,
                base_direction: paragraph.base_direction,
                strut_style: paragraph.strut_style,
            };
            let shaping_key = ShapingCacheKey::new(
                &input,
                request.styles,
                faces,
                &request.line_break.locale,
                request.target_profile,
            );
            let check = ShapingCheck::new(&input, request.styles, faces);
            if self.shaping.get(&shaping_key, &check).is_none() {
                let shaped = shape_paragraph(&input, request.styles, faces)?;
                self.shape_calls += 1;
                report.reshaped.push(index);
                self.shaping
                    .insert(shaping_key.clone(), check.clone(), shaped);
            }
            let line_key = LineLayoutCacheKey::new(
                shaping_key.clone(),
                &paragraph.style,
                request.line_break,
                request.max_width,
            );
            let line_check = LineCheck {
                shaping: check,
                style: paragraph.style,
                line_break: request.line_break.clone(),
            };
            if self.lines.get(&line_key, &line_check).is_none() {
                let shaped = self
                    .shaping
                    .peek(&shaping_key)
                    .ok_or(TextLayoutError::CacheEntryMissing)?;
                let breaks = line_break_opportunities(shaped.text(), request.line_break);
                let laid = lay_out_paragraph(shaped, &breaks, &paragraph.style, request.max_width)?;
                self.line_calls += 1;
                report.relaid.push(index);
                self.lines.insert(line_key.clone(), line_check, laid);
            }
            keys.push((shaping_key, line_key));
        }

        let mut paragraphs: Vec<&ParagraphLines> = Vec::with_capacity(keys.len());
        for (_, line_key) in &keys {
            paragraphs.push(
                self.lines
                    .peek(line_key)
                    .ok_or(TextLayoutError::CacheEntryMissing)?,
            );
        }
        let layout = compose_text(&paragraphs, request.paragraph_spacing, &request.text_box)?;

        // 이번 요청에 쓰인 항목만 남깁니다.
        let live_shaping: BTreeSet<ShapingCacheKey> = keys.iter().map(|(s, _)| s.clone()).collect();
        let live_lines: BTreeSet<LineLayoutCacheKey> = keys.into_iter().map(|(_, l)| l).collect();
        self.shaping.retain(|k| live_shaping.contains(k));
        self.lines.retain(|k| live_lines.contains(k));
        Ok((layout, report))
    }
}

/// 편집으로 바뀌는 paragraph 구간.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AffectedParagraphs {
    /// 편집 전 텍스트의 paragraph index 범위.
    pub old: Range<usize>,
    /// 편집 후 텍스트의 paragraph index 범위.
    pub new: Range<usize>,
}

/// `'\n'`으로 나눈 paragraph byte 범위(`'\n'` 제외). 빈 텍스트도 paragraph 하나입니다.
pub fn paragraph_ranges(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, _) in text.match_indices('\n') {
        out.push(start..i);
        start = i + 1;
    }
    out.push(start..text.len());
    out
}

/// 전체 텍스트의 `edit` byte 범위를 `replacement`로 바꿀 때 바뀌는 paragraph 구간을 계산합니다. 범위 앞
/// paragraph는 그대로이고, 범위 뒤 paragraph는 index만 `new.len() - old.len()`만큼 밀립니다.
///
/// `edit`이 문자 경계가 아니거나 텍스트를 벗어나면 `None`입니다.
pub fn affected_paragraphs(
    old_text: &str,
    edit: Range<usize>,
    replacement: &str,
) -> Option<AffectedParagraphs> {
    if edit.start > edit.end
        || edit.end > old_text.len()
        || !old_text.is_char_boundary(edit.start)
        || !old_text.is_char_boundary(edit.end)
    {
        return None;
    }
    let first = old_text[..edit.start].matches('\n').count();
    let old_last = first + old_text[edit.clone()].matches('\n').count();
    let new_last = first + replacement.matches('\n').count();
    Some(AffectedParagraphs {
        old: first..old_last + 1,
        new: first..new_last + 1,
    })
}
