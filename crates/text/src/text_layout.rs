//! 줄 높이·paragraph 간격·정렬 (X.10.2).
//!
//! 두 단계로 나눕니다.
//!
//! 1. [`lay_out_paragraph`] (paragraph 단위, 캐시 가능): X.10.1 줄 나누기 결과에 BiDi 줄 재배치(X.9.3)를
//!    적용해 줄마다 visual 순서 glyph([`LineGlyph`], 줄 시작 기준 x)를 놓고, 줄 높이·baseline을 정합니다.
//! 2. [`compose_text`] (text box 단위): paragraph를 위에서부터 쌓고 paragraph 간격을 넣은 뒤, **가로
//!    정렬**(paragraph 속성 [`TextAlign`])과 **text box 세로 정렬**([`VerticalAlign`] Top·Middle·Bottom)을
//!    따로 적용합니다. 두 정렬은 서로 독립입니다.
//!
//! 줄 높이(문서 `LineHeight`, VI.7.3)는 CSS 의미입니다(CSS 2 §10.8, IX.11.12, ADR-0075 개정 결정 12). 줄 상자 안의 inline
//! box(줄에 걸친 glyph run)마다 **자기 글꼴**의 ascent `A`·depth `D`로 자기 line-height `L`을 정하고, leading
//! `L − (A + D)`를 위아래로 반씩(위는 내림, 나머지는 아래) 더합니다. 문단 root inline box의 strut([`Strut`], 문단
//! typography의 첫 사용 가능 글꼴과 font-size)도 같은 규칙의 inline box 하나입니다. 모든 box는 baseline에 맞추므로 줄
//! 높이는 baseline 위로 가장 높은 box와 아래로 가장 깊은 box의 합이고, baseline은 위쪽 최댓값입니다. 그래서 크기가 섞인
//! 줄은 지정 line-height보다 클 수 있습니다.
//! - `Auto`(`normal`): `L = A + D + line gap`(box 자기 글꼴 metric).
//! - `Multiplier`(`<number>`): `L` = box **자기** 글꼴 크기 × 배율(1/1024 정수 배율, 반올림).
//! - `Fixed`(`<length>`): `L` = 고정 길이(box마다 같음).
//!
//! 크기가 하나인 문단(run과 strut의 metric·크기가 같음)의 결과는 이전 규칙(줄 전체 높이 하나와 최대 ascent·descent)과
//! 같습니다.
//!
//! 가로 정렬은 paragraph 기준 방향 기준입니다(Start = LTR 왼쪽·RTL 오른쪽). `Justify`는 마지막 줄과 강제
//! 줄바꿈 줄을 제외한 줄에서 줄 안 공백 segment에 남는 폭을 정수로 나눠 주고, 나머지 subpixel은 visual
//! 순서 앞쪽 공백부터 1씩 더합니다. 공백이 없으면 Start입니다. 모든 계산은 정수 subpixel입니다.

use std::ops::Range;

use crate::bidi::{BidiLevel, LineOrder};
use crate::line_break::BreakOpportunity;
use crate::line_layout::{break_lines, LineBreak, WrapMode};
use crate::paragraph::{
    GlyphRun, PositionedGlyph, ScaledLineMetrics, ShapedParagraph, TextLayoutError,
};
use crate::shaping::GlyphId;
use crate::units::{FontSize, TextUnit, UnitError};

/// 가로 정렬(문서 `TextAlignment`, VI.7.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TextAlign {
    /// 쓰기 방향 시작.
    #[default]
    Start,
    /// 가운데.
    Center,
    /// 쓰기 방향 끝.
    End,
    /// 양쪽(마지막 줄은 Start).
    Justify,
}

/// 줄 높이 배율(1/1024 단위 정수). `1024`가 1배입니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LineHeightRatio(u32);

impl LineHeightRatio {
    /// 1배.
    pub const ONE: LineHeightRatio = LineHeightRatio(1024);

    /// raw 값(1/1024 단위)으로 만듭니다. 0은 거부합니다.
    pub fn from_raw(per_1024: u32) -> Option<LineHeightRatio> {
        (per_1024 > 0).then_some(LineHeightRatio(per_1024))
    }

    /// raw 값.
    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// 줄 높이(문서 `LineHeight`, VI.7.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LineHeight {
    /// 글꼴 metric 기반.
    #[default]
    Auto,
    /// 글꼴 크기 배수.
    Multiplier(LineHeightRatio),
    /// 고정 높이.
    Fixed(TextUnit),
}

/// paragraph 레이아웃 속성(문서 `ParagraphStyle`, VI.7.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ParagraphLayoutStyle {
    /// 가로 정렬.
    pub align: TextAlign,
    /// 줄 높이.
    pub line_height: LineHeight,
    /// 줄바꿈 방식.
    pub wrap: WrapMode,
}

/// text box 세로 정렬(paragraph 가로 정렬과 별개).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum VerticalAlign {
    /// 위.
    #[default]
    Top,
    /// 가운데(넘치면 위로도 넘침).
    Middle,
    /// 아래(넘치면 위로 넘침).
    Bottom,
}

/// text box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct TextBox {
    /// 너비(없으면 내용 너비 = 가장 긴 줄).
    pub width: Option<TextUnit>,
    /// 높이(없으면 내용 높이).
    pub height: Option<TextUnit>,
    /// 세로 정렬.
    pub vertical_align: VerticalAlign,
}

/// 줄 위 glyph(줄 시작 기준, 정렬 전).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LineGlyph {
    /// glyph.
    pub glyph: GlyphId,
    /// paragraph byte offset(cluster 시작).
    pub cluster: u32,
    /// 줄 시작 기준 pen x(정렬·양쪽 정렬 전).
    pub x: TextUnit,
    /// advance.
    pub advance: TextUnit,
    /// glyph 가로 offset.
    pub x_offset: TextUnit,
    /// glyph 세로 offset(위가 양수).
    pub y_offset: TextUnit,
    /// glyph run index.
    pub run: usize,
    /// 양쪽 정렬 공간을 받는 공백 segment의 glyph인지.
    pub expansion: bool,
}

/// paragraph 안 줄 하나(정렬 전).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParagraphLine {
    /// 줄 나누기 결과.
    pub line: LineBreak,
    /// BiDi visual 순서.
    pub order: LineOrder,
    /// visual 순서 glyph.
    pub glyphs: Vec<LineGlyph>,
    /// 줄 높이.
    pub height: TextUnit,
    /// 줄 위에서 baseline까지.
    pub baseline: TextUnit,
    /// 줄 metric(최대 ascent·descent).
    pub metrics: ScaledLineMetrics,
}

/// Glyph 번호를 해석할 face와 style. glyph마다 복제하지 않고 run별로 보관합니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedRun {
    /// 실제 shaping instance. 해당 run에 사용 가능한 face가 없으면 None.
    pub face: Option<crate::font::FontFaceRef>,
    /// shaping에 사용한 글꼴 크기.
    pub size: FontSize,
    /// 입력 style index.
    pub style: u32,
}

/// paragraph 하나의 줄 목록 (X.10.2 1단계 결과, 캐시 단위).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParagraphLines {
    /// glyph의 run index 순서.
    pub runs: std::sync::Arc<[PlacedRun]>,
    /// 줄.
    pub lines: Vec<ParagraphLine>,
    /// 가로 정렬.
    pub align: TextAlign,
    /// paragraph 기준 level(정렬 방향).
    pub base_level: BidiLevel,
    /// 높이 합.
    pub height: TextUnit,
}

/// paragraph를 줄로 나누고 줄 높이·baseline·visual glyph를 정합니다 (X.10.2 1단계).
///
/// 줄마다 하는 일은 그 줄의 크기(glyph·segment·run 수)에 비례합니다. run·segment·BiDi paragraph는 논리
/// 순서로 정렬되어 있어 줄과 겹치는 구간을 이분 탐색으로 찾고, run glyph는 cluster 정렬 표([`ClusterIndex`])
/// 로 찾습니다. paragraph 전체 비용은 O(n log n)입니다.
pub fn lay_out_paragraph(
    shaped: &ShapedParagraph,
    breaks: &[BreakOpportunity],
    style: &ParagraphLayoutStyle,
    max_width: Option<TextUnit>,
) -> Result<ParagraphLines, TextLayoutError> {
    lay_out_paragraph_with_strut(shaped, breaks, style, Strut::of(shaped), max_width)
}

/// root inline box strut: 문단 typography의 첫 사용 가능 글꼴 metric과 font-size(CSS 2 §10.8.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Strut {
    /// 글꼴 metric(scaled).
    pub metrics: ScaledLineMetrics,
    /// 글꼴 크기. 없으면 `Multiplier`는 metric 높이(`A + D`)를 씁니다.
    pub font_size: Option<FontSize>,
}

impl Strut {
    /// shaping 결과의 기본값(첫 span style의 첫 사용 가능 face와 크기)으로 만든 strut. 문단 typography가 첫 span과
    /// 다르면 호출자가 [`lay_out_paragraph_with_strut`]에 문단 typography의 strut를 줍니다.
    pub fn of(shaped: &ShapedParagraph) -> Strut {
        Strut {
            metrics: shaped.default_metrics(),
            font_size: shaped.default_font_size(),
        }
    }
}

/// [`lay_out_paragraph`]에 문단 root inline box strut를 따로 주는 판.
pub fn lay_out_paragraph_with_strut(
    shaped: &ShapedParagraph,
    breaks: &[BreakOpportunity],
    style: &ParagraphLayoutStyle,
    strut: Strut,
    max_width: Option<TextUnit>,
) -> Result<ParagraphLines, TextLayoutError> {
    let bidi = &shaped.itemization().bidi;
    // 아래 이분 탐색이 기대는 불변식을 쓰는 곳에서도 확인합니다(debug 빌드, paragraph당 O(n) 한 번).
    // 깨지면 잘못된 배치를 조용히 내지 않고 panic합니다.
    let len = shaped.text().len();
    crate::tiling::debug_assert_tiles("glyph run", shaped.runs().iter().map(|r| &r.range), len);
    crate::tiling::debug_assert_tiles("segment", shaped.segments().iter().map(|s| &s.range), len);
    crate::tiling::debug_assert_tiles(
        "BiDi paragraph",
        bidi.paragraphs().iter().map(|(range, _)| range),
        len,
    );
    let breaks_out = break_lines(shaped, breaks, max_width, style.wrap)?;
    let index = ClusterIndex::new(shaped.runs());
    let mut lines = Vec::with_capacity(breaks_out.len());
    let mut total = 0i64;
    for line in breaks_out {
        let order = bidi.line_order(shaped.text(), line.range.clone())?;
        let glyphs = place_glyphs(shaped, &index, &line, &order)?;
        let metrics = line_metrics(shaped, &line.range);
        let (height, baseline) = line_box(shaped, &line.range, strut, style.line_height)?;
        total += i64::from(height.raw());
        lines.push(ParagraphLine {
            line,
            order,
            glyphs,
            height,
            baseline,
            metrics,
        });
    }
    Ok(ParagraphLines {
        runs: shaped
            .runs()
            .iter()
            .map(|run| PlacedRun {
                face: run.instance.clone(),
                size: run.font_size,
                style: run.style,
            })
            .collect(),
        lines,
        align: style.align,
        base_level: bidi.base_level(),
        height: TextUnit::from_i64(total)?,
    })
}

/// run마다 glyph를 (cluster, glyph index) 오름차순으로 정렬한 표. 줄 조각에 든 glyph를 run glyph 전체를
/// 훑지 않고 이분 탐색으로 찾습니다.
struct ClusterIndex(Vec<Vec<(u32, usize)>>);

impl ClusterIndex {
    fn new(runs: &[GlyphRun]) -> ClusterIndex {
        ClusterIndex(
            runs.iter()
                .map(|run| {
                    let mut sorted: Vec<(u32, usize)> = run
                        .glyphs
                        .iter()
                        .enumerate()
                        .map(|(i, g)| (g.cluster, i))
                        .collect();
                    sorted.sort_unstable();
                    sorted
                })
                .collect(),
        )
    }

    /// run `run`에서 cluster가 `piece` 안에 있는 glyph index. run glyph 순서(run 방향 visual 순서)입니다.
    fn glyphs_in(&self, run: usize, piece: &Range<usize>) -> Vec<usize> {
        let Some(sorted) = self.0.get(run) else {
            return Vec::new();
        };
        let lo = sorted.partition_point(|&(cluster, _)| (cluster as usize) < piece.start);
        let hi = sorted.partition_point(|&(cluster, _)| (cluster as usize) < piece.end);
        let mut picked: Vec<usize> = sorted[lo..hi].iter().map(|&(_, i)| i).collect();
        picked.sort_unstable();
        picked
    }
}

/// `range`와 겹치는 run과 그 index(논리 순서). run은 paragraph를 논리 순서로 빈틈·겹침 없이 나누므로(범위
/// 오름차순, `shape_paragraph` 불변식) 첫 run을 이분 탐색하고 겹치는 동안만 훑습니다. 불변식은 debug 빌드에서
/// `shape_paragraph`와 [`lay_out_paragraph`]가 확인합니다(`crate::tiling`).
fn overlapping_runs<'a>(
    runs: &'a [GlyphRun],
    range: &Range<usize>,
) -> impl Iterator<Item = (usize, &'a GlyphRun)> + 'a {
    let first = runs.partition_point(|run| run.range.end <= range.start);
    let end = range.end;
    runs[first..]
        .iter()
        .enumerate()
        .map(move |(i, run)| (first + i, run))
        .take_while(move |(_, run)| run.range.start < end)
}

/// 줄의 visual 순서 glyph를 줄 시작 기준으로 놓습니다.
fn place_glyphs(
    shaped: &ShapedParagraph,
    index: &ClusterIndex,
    line: &LineBreak,
    order: &LineOrder,
) -> Result<Vec<LineGlyph>, TextLayoutError> {
    let runs = shaped.runs();
    let segments = shaped.segments();
    // 줄 끝 hanging 공백 앞까지가 양쪽 정렬 공간을 받을 수 있는 구간입니다.
    let content_end = line.range.end - trailing_len(shaped, line);
    let mut out = Vec::new();
    let mut pen = 0i64;
    for visual in order.visual_runs() {
        // visual run 안의 glyph run 조각: 논리 순서, RTL이면 역순.
        let mut pieces: Vec<(usize, Range<usize>)> = overlapping_runs(runs, &visual.range)
            .filter_map(|(i, run)| {
                let start = run.range.start.max(visual.range.start);
                let end = run.range.end.min(visual.range.end);
                (start < end).then_some((i, start..end))
            })
            .collect();
        if visual.level.is_rtl() {
            pieces.reverse();
        }
        for (run_index, piece) in pieces {
            let run = &runs[run_index];
            let mut glyphs: Vec<&PositionedGlyph> = index
                .glyphs_in(run_index, &piece)
                .into_iter()
                .filter_map(|i| run.glyphs.get(i))
                .collect();
            // run glyph는 run 방향 visual 순서입니다. 조각 level 방향이 다르면(L1로 바뀐 공백) 뒤집습니다.
            if run.level.is_rtl() != visual.level.is_rtl() {
                glyphs.reverse();
            }
            for g in glyphs {
                let expansion = segments
                    .binary_search_by(|s| {
                        if s.range.end <= g.cluster as usize {
                            std::cmp::Ordering::Less
                        } else if s.range.start > g.cluster as usize {
                            std::cmp::Ordering::Greater
                        } else {
                            std::cmp::Ordering::Equal
                        }
                    })
                    .ok()
                    .and_then(|i| segments.get(i))
                    .is_some_and(|s| s.is_whitespace && s.range.end <= content_end);
                out.push(LineGlyph {
                    glyph: g.glyph,
                    cluster: g.cluster,
                    x: TextUnit::from_i64(pen)?,
                    advance: g.x_advance,
                    x_offset: g.x_offset,
                    y_offset: g.y_offset,
                    run: run_index,
                    expansion,
                });
                pen += i64::from(g.x_advance.raw());
            }
        }
    }
    Ok(out)
}

/// 줄 끝 hanging 공백 byte 길이. segment는 논리 순서로 빈틈없이 이어지므로(범위 오름차순) 줄 끝 segment를
/// 이분 탐색하고, 거기서 거꾸로 줄 안 공백 segment인 동안만 훑습니다. 불변식은 debug 빌드에서
/// [`lay_out_paragraph`]가 확인합니다.
fn trailing_len(shaped: &ShapedParagraph, line: &LineBreak) -> usize {
    let segments = shaped.segments();
    let end = segments.partition_point(|s| s.range.end <= line.range.end);
    segments[..end]
        .iter()
        .rev()
        .take_while(|s| s.range.start >= line.range.start && s.is_whitespace)
        .map(|s| s.range.len())
        .sum()
}

/// 줄에 걸친 run의 최대 metric(표시·caret용). run이 없으면 paragraph 기본값.
fn line_metrics(shaped: &ShapedParagraph, range: &Range<usize>) -> ScaledLineMetrics {
    let mut metrics: Option<ScaledLineMetrics> = None;
    for (_, run) in overlapping_runs(shaped.runs(), range) {
        let m = metrics.get_or_insert(run.metrics);
        m.ascent = m.ascent.max(run.metrics.ascent);
        m.descent = m.descent.min(run.metrics.descent);
        m.line_gap = m.line_gap.max(run.metrics.line_gap);
    }
    metrics.unwrap_or(shaped.default_metrics())
}

/// inline box 하나의 (baseline 위, baseline 아래) 크기. CSS half-leading: leading `L − (A + D)`의 내림 절반을 위에,
/// 나머지를 아래에 더합니다.
fn inline_box(
    metrics: ScaledLineMetrics,
    font_size: Option<FontSize>,
    mode: LineHeight,
) -> (i64, i64) {
    let ascent = i64::from(metrics.ascent.raw());
    let depth = -i64::from(metrics.descent.raw());
    let content = ascent + depth;
    let height = match mode {
        LineHeight::Auto => content + i64::from(metrics.line_gap.raw()),
        LineHeight::Multiplier(ratio) => {
            let size = font_size.map_or(content, |s| i64::from(s.raw()));
            let product = size * i64::from(ratio.raw());
            (product + 512).div_euclid(1024)
        }
        LineHeight::Fixed(fixed) => i64::from(fixed.raw()),
    };
    let leading = height - content;
    let top = leading.div_euclid(2);
    (ascent + top, depth + (leading - top))
}

/// (줄 높이, 줄 위→baseline). strut와 줄에 걸친 run(글꼴이 있는 것)마다 inline box를 만들어 baseline에 맞춥니다.
fn line_box(
    shaped: &ShapedParagraph,
    range: &Range<usize>,
    strut: Strut,
    mode: LineHeight,
) -> Result<(TextUnit, TextUnit), UnitError> {
    let (mut above, mut below) = inline_box(strut.metrics, strut.font_size, mode);
    for (_, run) in overlapping_runs(shaped.runs(), range) {
        // 글꼴이 없는 run(metric 0)은 glyph가 없어 inline box 높이에 들어가지 않습니다.
        if run.metrics == ScaledLineMetrics::default() {
            continue;
        }
        let (a, b) = inline_box(run.metrics, Some(run.font_size), mode);
        above = above.max(a);
        below = below.max(b);
    }
    Ok((
        TextUnit::from_i64(above + below)?,
        TextUnit::from_i64(above)?,
    ))
}

/// 최종 위치 glyph(text box 좌상단 기준).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PlacedGlyph {
    /// glyph.
    pub glyph: GlyphId,
    /// paragraph byte offset.
    pub cluster: u32,
    /// pen x(정렬·양쪽 정렬 반영).
    pub x: TextUnit,
    /// baseline y.
    pub baseline: TextUnit,
    /// advance(양쪽 정렬 추가분 제외).
    pub advance: TextUnit,
    /// 양쪽 정렬로 이 glyph 뒤에 더한 폭.
    pub justify_extra: TextUnit,
    /// glyph offset.
    pub x_offset: TextUnit,
    /// glyph offset(위가 양수).
    pub y_offset: TextUnit,
    /// glyph run index.
    pub run: usize,
}

/// 최종 줄.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PositionedLine {
    /// paragraph index.
    pub paragraph: usize,
    /// paragraph 안 줄 index.
    pub line: usize,
    /// paragraph byte 범위.
    pub range: Range<usize>,
    /// 줄 위 y.
    pub top: TextUnit,
    /// 줄 높이.
    pub height: TextUnit,
    /// baseline y.
    pub baseline: TextUnit,
    /// 줄 내용 시작 x(정렬 반영).
    pub x: TextUnit,
    /// 줄 내용 폭(양쪽 정렬 반영, 끝 공백 제외).
    pub width: TextUnit,
    /// glyph(visual 순서).
    pub glyphs: Vec<PlacedGlyph>,
    /// BiDi visual 순서와 logical cluster mapping(caret·hit test용, X.10.3).
    pub order: LineOrder,
}

/// text box 레이아웃 결과 (X.10.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextLayout {
    /// paragraph 및 glyph run index로 찾는 shaping 결과.
    pub runs: Vec<std::sync::Arc<[PlacedRun]>>,
    /// 모든 줄(paragraph 순서).
    pub lines: Vec<PositionedLine>,
    /// box 너비(지정값 또는 내용 너비).
    pub width: TextUnit,
    /// box 높이(지정값 또는 내용 높이).
    pub height: TextUnit,
    /// 내용 높이(paragraph 간격 포함).
    pub content_height: TextUnit,
    /// 세로 정렬로 내용을 내린 양(넘치면 음수 가능).
    pub content_top: TextUnit,
}

impl TextLayout {
    /// 첫 줄 baseline(줄이 없으면 `None`).
    pub fn first_baseline(&self) -> Option<TextUnit> {
        self.lines.first().map(|l| l.baseline)
    }

    /// 마지막 줄 baseline.
    pub fn last_baseline(&self) -> Option<TextUnit> {
        self.lines.last().map(|l| l.baseline)
    }

    /// 논리 레이아웃 canonical bytes (X.10.7). 플랫폼 간 비교·golden에 씁니다.
    ///
    /// ```text
    /// [4] "STXL"  u16 version(1)
    /// i32 width, height, content_height, content_top   u32 줄 수
    /// 줄마다: u32 paragraph, line, range start, range end
    ///         i32 top, height, baseline, x, width     u32 glyph 수
    ///         glyph마다: u32 glyph id, cluster  i32 x, baseline, advance, justify_extra, x_offset, y_offset
    /// ```
    ///
    /// 모든 정수는 little-endian입니다. 값은 정수 subpixel이므로 같은 입력·같은 폰트 bytes는 같은 bytes를
    /// 냅니다. 개수·offset은 `u32`로 기록합니다(텍스트 길이는 shaping 단계에서 `u32`로 제한됨).
    pub fn encode_logical(&self) -> Vec<u8> {
        fn u32_of(value: usize) -> [u8; 4] {
            u32::try_from(value).unwrap_or(u32::MAX).to_le_bytes()
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"STXL");
        out.extend_from_slice(&1u16.to_le_bytes());
        for value in [
            self.width,
            self.height,
            self.content_height,
            self.content_top,
        ] {
            out.extend_from_slice(&value.raw().to_le_bytes());
        }
        out.extend_from_slice(&u32_of(self.lines.len()));
        for line in &self.lines {
            for value in [line.paragraph, line.line, line.range.start, line.range.end] {
                out.extend_from_slice(&u32_of(value));
            }
            for value in [line.top, line.height, line.baseline, line.x, line.width] {
                out.extend_from_slice(&value.raw().to_le_bytes());
            }
            out.extend_from_slice(&u32_of(line.glyphs.len()));
            for g in &line.glyphs {
                out.extend_from_slice(&g.glyph.raw().to_le_bytes());
                out.extend_from_slice(&g.cluster.to_le_bytes());
                for value in [
                    g.x,
                    g.baseline,
                    g.advance,
                    g.justify_extra,
                    g.x_offset,
                    g.y_offset,
                ] {
                    out.extend_from_slice(&value.raw().to_le_bytes());
                }
            }
        }
        out
    }
}

/// paragraph를 쌓고 정렬합니다 (X.10.2 2단계). `paragraph_spacing`은 paragraph 사이에만 넣습니다.
pub fn compose_text(
    paragraphs: &[&ParagraphLines],
    paragraph_spacing: TextUnit,
    text_box: &TextBox,
) -> Result<TextLayout, TextLayoutError> {
    let content_width = paragraphs
        .iter()
        .flat_map(|p| p.lines.iter())
        .map(|l| l.line.width)
        .max()
        .unwrap_or(TextUnit::ZERO);
    let box_width = text_box.width.unwrap_or(content_width);
    let mut content_height = 0i64;
    for (i, p) in paragraphs.iter().enumerate() {
        content_height += i64::from(p.height.raw());
        if i + 1 < paragraphs.len() {
            content_height += i64::from(paragraph_spacing.raw());
        }
    }
    let box_height = match text_box.height {
        Some(h) => i64::from(h.raw()),
        None => content_height,
    };
    let content_top = match text_box.vertical_align {
        VerticalAlign::Top => 0,
        VerticalAlign::Middle => (box_height - content_height).div_euclid(2),
        VerticalAlign::Bottom => box_height - content_height,
    };

    let mut lines = Vec::new();
    let mut y = content_top;
    for (p_index, paragraph) in paragraphs.iter().enumerate() {
        let last_line = paragraph.lines.len().saturating_sub(1);
        for (l_index, line) in paragraph.lines.iter().enumerate() {
            let free = i64::from(box_width.raw()) - i64::from(line.line.width.raw());
            let justify = paragraph.align == TextAlign::Justify
                && l_index != last_line
                && !line.line.hard_break
                && free > 0;
            let opportunities = line.glyphs.iter().filter(|g| g.expansion).count() as i64;
            let (x, extra, remainder) = if justify && opportunities > 0 {
                (0, free / opportunities, free % opportunities)
            } else {
                let start_is_left = !paragraph.base_level.is_rtl();
                let x = match (paragraph.align, start_is_left) {
                    (TextAlign::Center, _) => free.div_euclid(2),
                    (TextAlign::Start | TextAlign::Justify, true) | (TextAlign::End, false) => 0,
                    (TextAlign::Start | TextAlign::Justify, false) | (TextAlign::End, true) => free,
                };
                (x, 0, 0)
            };
            let baseline = y + i64::from(line.baseline.raw());
            let mut shift = 0i64;
            let mut seen = 0i64;
            let mut glyphs = Vec::with_capacity(line.glyphs.len());
            for g in &line.glyphs {
                let mut add = 0i64;
                if g.expansion && (extra > 0 || remainder > 0) {
                    add = extra + i64::from(seen < remainder);
                    seen += 1;
                }
                glyphs.push(PlacedGlyph {
                    glyph: g.glyph,
                    cluster: g.cluster,
                    x: TextUnit::from_i64(x + i64::from(g.x.raw()) + shift)?,
                    baseline: TextUnit::from_i64(baseline)?,
                    advance: g.advance,
                    justify_extra: TextUnit::from_i64(add)?,
                    x_offset: g.x_offset,
                    y_offset: g.y_offset,
                    run: g.run,
                });
                shift += add;
            }
            lines.push(PositionedLine {
                paragraph: p_index,
                line: l_index,
                range: line.line.range.clone(),
                top: TextUnit::from_i64(y)?,
                height: line.height,
                baseline: TextUnit::from_i64(baseline)?,
                x: TextUnit::from_i64(x)?,
                width: TextUnit::from_i64(i64::from(line.line.width.raw()) + shift)?,
                glyphs,
                order: line.order.clone(),
            });
            y += i64::from(line.height.raw());
        }
        if p_index + 1 < paragraphs.len() {
            y += i64::from(paragraph_spacing.raw());
        }
    }
    Ok(TextLayout {
        runs: paragraphs.iter().map(|p| p.runs.clone()).collect(),
        lines,
        width: box_width,
        height: TextUnit::from_i64(box_height)?,
        content_height: TextUnit::from_i64(content_height)?,
        content_top: TextUnit::from_i64(content_top)?,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::line_break::{line_break_opportunities, LineBreakOptions};
    use crate::shaping::LanguageTag;

    pub(crate) fn breaks(text: &str) -> Vec<BreakOpportunity> {
        line_break_opportunities(
            text,
            &LineBreakOptions::new(LanguageTag::parse("en").expect("en")),
        )
    }
}
