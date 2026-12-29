//! Deterministic document typography, line breaking and glyph placement.
//! Canvas and offline callers supply their own font loading and invalidation policy.

use std::{collections::BTreeMap, path::Path};
use stellar_core_types::{
    color::Color,
    font::{FontFaceRef, FontSource, FontVariation, OpenTypeTag},
    typography::{FontSize as CssSize, FontStyle, LineHeight as CssHeight},
    value::{Size2, Transform2D},
};
use stellar_document::{
    modifier::{ModifierPayload, ModifierStack},
    text::{TextAlignment, TextPayload, WrappingMode},
    text_styles::DocumentTextStyles,
};
use stellar_text::{
    registry::{FontFaceKey, FontRegistry},
    shaping::{self, FontFace},
    text_layout::TextLayout,
    units::{FontSize, TextUnit, SUBPIXELS_PER_PX},
};

use stellar_text::{
    bidi::BaseDirection,
    cache::TargetProfileKey,
    fallback::FontFallbackChain,
    font_runs::{LoadedFaces, ShapingStyle},
    incremental::{IncrementalTextLayout, LayoutRequest, ParagraphSpec},
    itemize::StyleSpan,
    line_break::{line_break_opportunities, LineBreakOptions},
    line_layout::WrapMode,
    paragraph::TextStyleSpec,
    registry::InMemoryFontRegistry,
    shaping::{FontFeature, LanguageTag},
    text_layout::{ParagraphLayoutStyle, TextAlign, TextBox},
};

fn px(unit: TextUnit) -> f32 {
    unit.raw() as f32 / SUBPIXELS_PER_PX as f32
}

/// CSS `font-size: medium`의 화면 해석(1/64 px). design profile이 없을 때의 UA 기본값입니다.
const MEDIUM_SUBPIXELS: u32 = 16 * 64;

/// CSS initial `color`(canvastext)의 밝은 화면 해석.
fn initial_text_color() -> Color {
    Color::new(stellar_core_types::color::ColorSpace::Srgb, 0., 0., 0., 1.).expect("불투명 검정")
}

/// 한 줄의 문자/byte 경계와 문서 scalar offset 시작점.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParagraphOffsets {
    /// Index of the first scalar in this paragraph.
    pub start: u32,
    /// Byte boundaries of scalars in the paragraph.
    pub bytes: Vec<usize>,
}

/// 문서 Text 배치의 줄바꿈 옵션(배치와 min-content가 같이 씀).
fn line_break_options() -> Option<LineBreakOptions> {
    Some(LineBreakOptions::new(LanguageTag::parse("und").ok()?))
}

/// Whether a visible character of `content`, the text of this layout, fell back to the missing glyph.
pub fn has_missing_visible_glyph(layout: &TextLayout, content: &str) -> bool {
    use stellar_text::{font_runs::is_default_ignorable, shaping::GlyphId};
    let paragraphs: Vec<&str> = content.split('\n').collect();
    layout.lines.iter().any(|line| {
        let text_of = |glyph: usize| {
            let cluster = line.order.cluster_at(glyph)?;
            let range = line.order.clusters().get(cluster)?;
            paragraphs.get(line.paragraph)?.get(range.clone())
        };
        line.glyphs
            .iter()
            .filter(|glyph| glyph.glyph == GlyphId::NOTDEF)
            .any(|glyph| {
                text_of(glyph.cluster as usize).is_none_or(|text| {
                    text.chars()
                        .any(|c| !c.is_whitespace() && !is_default_ignorable(c))
                })
            })
    })
}

/// Line metrics used by layout before any outline or atlas work.
pub struct ShapedText {
    /// Glyph positions and line metrics at the requested width.
    pub layout: TextLayout,
    /// Offsets for caret movement and selection.
    pub offsets: Vec<ParagraphOffsets>,
    /// An explicit family could not be loaded. The default chain supplied its glyphs.
    pub fallback: bool,
    /// Resolved text color.
    pub fill: Color,
}

impl ShapedText {
    /// 첫 줄 baseline(text box 위쪽 기준 px). 줄이 없으면 `None`입니다.
    pub fn first_baseline(&self) -> Option<f32> {
        self.layout.first_baseline().map(px)
    }

    /// Intrinsic minimum width of this zero-width layout.
    pub fn min_content_width(&self, content: &str) -> Option<f32> {
        min_content_width(&self.layout, content)
    }
}

/// CSS min-content 너비(px). 이 배치는 줄 너비 0으로 한 결과여야 합니다(ADR-0134 결정 1).
///
/// text 엔진은 기회 사이 구간이 줄보다 넓으면 비상 줄바꿈(`overflow-wrap: break-word`)을 합니다. CSS에서 이 비상
/// 줄바꿈은 min-content에 들어가지 않으므로, 줄바꿈 기회(같은 엔진의 [`line_break_opportunities`], 배치와 같은 옵션)에서
/// 끝나지 않은 줄을 다음 줄과 이어 붙인 단위 중 가장 넓은 것을 돌려줍니다. `content`는 배치한 Text 내용입니다.
pub fn min_content_width(layout: &TextLayout, content: &str) -> Option<f32> {
    let options = line_break_options()?;
    let paragraphs: Vec<&str> = content.split('\n').collect();
    let mut opportunities: Option<(usize, std::collections::HashSet<usize>)> = None;
    let (mut widest, mut unit) = (0i64, 0i64);
    for line in &layout.lines {
        let text = paragraphs.get(line.paragraph)?;
        if opportunities.as_ref().map(|(p, _)| *p) != Some(line.paragraph) {
            widest = widest.max(unit);
            unit = 0;
            let offsets = line_break_opportunities(text, &options)
                .into_iter()
                .map(|b| b.offset)
                .collect();
            opportunities = Some((line.paragraph, offsets));
        }
        unit += i64::from(line.width.raw());
        let ends_unit = line.range.end >= text.len()
            || opportunities
                .as_ref()
                .is_some_and(|(_, o)| o.contains(&line.range.end));
        if ends_unit {
            widest = widest.max(unit);
            unit = 0;
        }
    }
    Some(px(TextUnit::from_i64(widest.max(unit)).ok()?))
}

/// Policies can request a face asynchronously or resolve it immediately.
pub trait FaceProvider {
    /// Faces in platform fallback order, once available.
    fn defaults(&self) -> Option<&'static [(FontFaceRef, FontFace)]>;
    /// A project face checked against the document's asset record and parser policy.
    fn project_face(
        &self,
        root: &Path,
        styles: &DocumentTextStyles,
        face: &FontFaceRef,
    ) -> Option<FontFace>;
}

/// Resolved faces for one document and one parser policy.
#[derive(Debug, Default)]
pub struct DocumentFonts {
    registry: InMemoryFontRegistry,
    faces: LoadedFaces,
    defaults: Option<Vec<FontFaceRef>>,
}

/// Input for a single Text node. Width is expressed in 1/64 px, or unbounded if absent.
pub struct TextRequest<'a> {
    /// Project containing any registered font assets.
    pub root: &'a Path,
    /// Final values after applying bindings and overrides.
    pub payload: &'a TextPayload,
    /// Typography resources of this document.
    pub table: &'a DocumentTextStyles,
    /// Paint and transform in document order.
    pub modifiers: Option<&'a ModifierStack>,
    /// Available line width.
    pub width: Option<i32>,
}

impl DocumentFonts {
    /// The registry and corresponding loaded faces used to shape the document.
    pub fn loaded(&self) -> (&InMemoryFontRegistry, &LoadedFaces) {
        (&self.registry, &self.faces)
    }

    fn insert(
        &mut self,
        source: FontSource,
        face: &stellar_core_types::font::FontFaceRef,
        font: shaping::FontFace,
    ) -> Option<()> {
        let handle = self
            .registry
            .register(source, FontFaceKey::from(face))
            .ok()?;
        self.faces.insert(handle, font);
        Some(())
    }

    /// 기본 chain을 registry에 한 번 넣고 그 참조를 돌려줍니다. 아직 읽는 중이거나 하나도 없으면 `None`입니다.
    fn default_chain(
        &mut self,
        provider: &impl FaceProvider,
    ) -> Option<Vec<stellar_core_types::font::FontFaceRef>> {
        if self.defaults.is_none() {
            let faces = provider.defaults()?;
            let mut refs = Vec::with_capacity(faces.len());
            for (reference, face) in faces {
                if self.registry.lookup(FontFaceKey::from(reference)).is_none() {
                    self.insert(FontSource::System, reference, face.clone())?;
                }
                refs.push(reference.clone());
            }
            self.defaults = Some(refs);
        }
        self.defaults.clone().filter(|refs| !refs.is_empty())
    }

    fn register(
        &mut self,
        provider: &impl FaceProvider,
        styles: &DocumentTextStyles,
        root: &Path,
        face: &stellar_core_types::font::FontFaceRef,
    ) -> Option<()> {
        if face.source() != FontSource::Project || !styles.fonts.contains_key(&face.file_hash()) {
            return None;
        }
        let key = FontFaceKey::from(face);
        if self.registry.lookup(key).is_none() {
            // 읽는 중이면 이번 layout은 기본 chain으로 대체하고, 다 읽은 뒤 scene을 다시 만듭니다.
            let font = provider.project_face(root, styles, face)?;
            self.insert(FontSource::Project, face, font)?;
        }
        Some(())
    }

    /// Shape and break lines without touching an atlas or generating outlines.
    pub fn shape(
        &mut self,
        provider: &impl FaceProvider,
        request: TextRequest<'_>,
        engine: &mut IncrementalTextLayout,
    ) -> Option<(ShapedText, Size2, Transform2D)> {
        let TextRequest {
            root,
            payload,
            table,
            modifiers,
            width,
        } = request;
        let max_width = width.map(TextUnit::from_raw);
        let mut transform = Transform2D::identity();
        let mut modifier_fill = None;
        if let Some(stack) = modifiers {
            for entry in stack.entries().iter().filter(|e| e.enabled) {
                match entry.payload {
                    ModifierPayload::Transform(next) if modifier_fill.is_none() => {
                        transform = transform.then(&next).ok()?;
                    }
                    ModifierPayload::Fill { color } if modifier_fill.is_none() => {
                        modifier_fill = Some(color);
                    }
                    _ => return None,
                }
            }
        }
        // 저장 이전/legacy run은 겹치거나 순서가 바뀔 수 있습니다. 편집기의 나중 run 우선 규칙을 씁니다.
        let raw_runs = payload.style_runs();
        let normalized;
        let runs = if raw_runs
            .windows(2)
            .all(|p| p[0].range.end <= p[1].range.start)
        {
            raw_runs
        } else {
            normalized = stellar_document::text::normalize_style_runs(raw_runs, &[]);
            &normalized
        };
        let mut paragraphs = Vec::new();
        let mut offsets = Vec::new();
        let mut spans = Vec::new();
        let mut scalar = 0u32;
        let mut style_ids = BTreeMap::new();
        // span이 쓰는 style index. strut 전용 style(문단 root)은 색 판정에 넣지 않습니다(그 style로 그리는 글자 없음).
        let mut drawn = std::collections::BTreeSet::new();
        let mut cursor = 0;
        for (p, line) in payload
            .paragraphs()
            .iter()
            .zip(payload.content().split('\n'))
        {
            let paragraph = table.paragraphs.get(&p.style)?;
            // 문단 줄 높이(ADR-0146 결정 6): 문단 값이 `Auto`가 아니면 그 값, 아니면 문단 root typography의 CSS
            // `line-height`. run typography의 값이 root와 다르면 엔진이 표현하지 못하므로 이 경로로 그리지 않습니다.
            let root_line_height = table
                .resolve(p.style, None)?
                .typography
                .record()
                .ok()?
                .line_height;
            let line_height = match paragraph.line_height {
                stellar_document::text::LineHeight::Auto => css_line_height(root_line_height)?,
                explicit => paragraph_line_height(explicit)?,
            };
            // 문단 root inline box(strut)는 문단 typography를 run 없이 해석한 style입니다(IX.11.12).
            let next = u32::try_from(style_ids.len()).ok()?;
            let strut = *style_ids.entry((p.style, None)).or_insert(next);
            let mut bytes: Vec<_> = line.char_indices().map(|(pos, _)| pos).collect();
            bytes.push(line.len());
            let len = u32::try_from(bytes.len() - 1).ok()?;
            let end = scalar.checked_add(len)?;
            let mut line_spans = Vec::new();
            let mut lo = scalar;
            while lo < end || (len == 0 && line_spans.is_empty()) {
                while runs.get(cursor).is_some_and(|r| r.range.end.0 <= lo) {
                    cursor += 1;
                }
                let (run, hi) = match runs.get(cursor) {
                    Some(r) if r.range.start.0 <= lo && lo < r.range.end.0 => {
                        (Some(r.style), end.min(r.range.end.0))
                    }
                    Some(r) => (None, end.min(r.range.start.0)),
                    None => (None, end),
                };
                if let Some(run) = run {
                    let typography = table
                        .resolve(p.style, Some(run))?
                        .typography
                        .record()
                        .ok()?;
                    if typography.line_height != root_line_height {
                        return None;
                    }
                }
                let next = u32::try_from(style_ids.len()).ok()?;
                let index = *style_ids.entry((p.style, run)).or_insert(next);
                drawn.insert(index);
                line_spans.push(StyleSpan {
                    range: bytes[(lo - scalar) as usize]..bytes[(hi - scalar) as usize],
                    style: index,
                    language: None,
                });
                if hi == end {
                    break;
                }
                lo = hi;
            }
            offsets.push(ParagraphOffsets {
                start: scalar,
                bytes,
            });
            scalar = end.checked_add(1)?;
            paragraphs.push((
                line,
                ParagraphLayoutStyle {
                    align: match paragraph.alignment {
                        TextAlignment::Start => TextAlign::Start,
                        TextAlignment::End => TextAlign::End,
                        TextAlignment::Center => TextAlign::Center,
                        TextAlignment::Justify => TextAlign::Justify,
                    },
                    wrap: match paragraph.wrapping {
                        WrappingMode::Wrap => WrapMode::Wrap,
                        WrappingMode::NoWrap => WrapMode::NoWrap,
                    },
                    line_height,
                },
                strut,
            ));
            spans.push(line_spans);
        }
        let mut keys: Vec<_> = style_ids.into_iter().collect();
        keys.sort_by_key(|(_, i)| *i);
        let mut fonts = Vec::new();
        let mut fallback = false;
        let mut color = None;
        for ((paragraph, run), index) in keys {
            let style = table.resolve(paragraph, run)?;
            let fill = modifier_fill
                .or(style.fill)
                .unwrap_or_else(initial_text_color);
            if drawn.contains(&index)
                && color.replace(fill).is_some_and(|previous| previous != fill)
            {
                return None;
            }
            let typography = style.typography.record().ok()?;
            let size = match typography.size {
                CssSize::Subpixels(size) => size,
                CssSize::Medium => MEDIUM_SUBPIXELS,
            };
            let spacing = style
                .run
                .and_then(|r| r.letter_spacing)
                .unwrap_or(typography.letter_spacing);
            if typography.weight.get() != 400.
                || typography.stretch_percent.get() != 100.
                || typography.style != FontStyle::Normal
            {
                return None;
            }
            let mut refs = Vec::new();
            for family in &typography.families {
                if let Some(face) = &family.face {
                    if self.register(provider, table, root, face).is_some() {
                        refs.push(face.clone());
                    }
                }
            }
            if refs.is_empty() {
                // CSS initial family(빈 목록)이거나 지정한 face를 하나도 쓸 수 없으면 기본 chain으로 그립니다.
                fallback |= !typography.families.is_empty();
                refs = self.default_chain(provider)?;
            }
            let mut features = Vec::new();
            let mut axes = Vec::new();
            if let Some(r) = style.run {
                for (t, v) in r.features() {
                    features.push(FontFeature {
                        tag: OpenTypeTag::new(t.bytes())?,
                        value: *v,
                    });
                }
                for (t, v) in r.variations() {
                    axes.push(FontVariation {
                        tag: OpenTypeTag::new(t.bytes())?,
                        value: *v,
                    });
                }
            }
            fonts.push((
                FontFallbackChain::new(refs).ok()?,
                ShapingStyle::new(features, axes),
                FontSize::from_raw(i32::try_from(size).ok()?).ok()?,
                spacing,
            ));
        }
        let styles: Vec<_> = fonts
            .iter()
            .map(|(chain, shaping, size, spacing)| TextStyleSpec {
                chain: chain.resolve(&self.registry),
                shaping: shaping.clone(),
                font_size: *size,
                letter_spacing: *spacing,
            })
            .collect();
        let specs: Vec<_> = paragraphs
            .iter()
            .zip(&spans)
            .map(|((line, style, strut), spans)| ParagraphSpec {
                text: line,
                style: *style,
                spans,
                base_direction: BaseDirection::Auto,
                strut_style: Some(*strut),
            })
            .collect();
        let request = LayoutRequest {
            paragraphs: &specs,
            styles: &styles,
            line_break: &line_break_options()?,
            target_profile: TargetProfileKey(0),
            max_width,
            paragraph_spacing: TextUnit::ZERO,
            text_box: TextBox::default(),
        };
        let (layout, _) = engine.layout(&request, &self.faces).ok()?;
        let bounds = Size2::new(px(layout.width), px(layout.height)).ok()?;
        Some((
            ShapedText {
                layout,
                offsets,
                fill: color?,
                fallback,
            },
            bounds,
            transform,
        ))
    }
}

/// CSS `line-height` 계산값(typography record) → text 엔진 줄 높이(ADR-0146 결정 6). 범위 밖이면 `None`입니다.
fn css_line_height(value: CssHeight) -> Option<stellar_text::text_layout::LineHeight> {
    use stellar_text::text_layout::{LineHeight, LineHeightRatio};
    Some(match value {
        CssHeight::Normal => LineHeight::Auto,
        CssHeight::Number(ratio) => LineHeight::Multiplier(LineHeightRatio::from_raw(
            u32::try_from((f64::from(ratio.get()) * 1024.0).round() as i64).ok()?,
        )?),
        CssHeight::Subpixels(raw) => {
            LineHeight::Fixed(TextUnit::from_raw(i32::try_from(raw).ok()?))
        }
    })
}

/// 문단 `ParagraphStyle.line_height`(같은 CSS 의미, `Auto` 아님) → text 엔진 줄 높이.
fn paragraph_line_height(
    value: stellar_document::text::LineHeight,
) -> Option<stellar_text::text_layout::LineHeight> {
    use stellar_document::text::LineHeight as Paragraph;
    use stellar_text::text_layout::{LineHeight, LineHeightRatio};
    Some(match value {
        Paragraph::Auto => LineHeight::Auto,
        Paragraph::Multiplier(ratio) => LineHeight::Multiplier(LineHeightRatio::from_raw(
            u32::try_from((f64::from(ratio.get()) * 1024.0).round() as i64).ok()?,
        )?),
        Paragraph::Fixed(px) => LineHeight::Fixed(TextUnit::from_raw(
            i32::try_from(
                (f64::from(px.get()) * f64::from(stellar_text::units::SUBPIXELS_PER_PX)).round()
                    as i64,
            )
            .ok()?,
        )),
    })
}

/// One snapshot's layout engine. Project fonts go through the same check as on the canvas.
#[derive(Default)]
pub struct SavedLayout {
    fonts: DocumentFonts,
    engine: IncrementalTextLayout,
}

struct CheckedFaces<'a>(&'a dyn super::check::FontFaceCheck);

impl FaceProvider for CheckedFaces<'_> {
    fn defaults(&self) -> Option<&'static [(FontFaceRef, FontFace)]> {
        Some(super::defaults::default_faces())
    }

    fn project_face(
        &self,
        root: &Path,
        styles: &DocumentTextStyles,
        face: &FontFaceRef,
    ) -> Option<FontFace> {
        super::document::load_document_face(root, styles, face, self.0).ok()
    }
}

impl SavedLayout {
    /// Evaluate the resolved text, loading fonts as needed on the calling thread.
    pub fn shape(
        &mut self,
        request: TextRequest<'_>,
        check: &dyn super::check::FontFaceCheck,
    ) -> Option<(ShapedText, Size2, Transform2D)> {
        self.fonts
            .shape(&CheckedFaces(check), request, &mut self.engine)
    }

    /// Keep the exact faces for export once layout is finished.
    pub fn into_fonts(self) -> DocumentFonts {
        self.fonts
    }
}
