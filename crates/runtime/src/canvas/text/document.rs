//! 저장된 문단/문자의 명시적 스타일로 layout을 만들고 같은 layout에서 picking·caret을 구합니다.
//!
//! 문서가 정하지 않은 값은 CSS initial의 화면 해석을 씁니다(ADR-0067 §5): family 없음은 기본 chain, medium은
//! 16px, 글자색 없음은 검정입니다. 글꼴 파일은 [`super::fonts::FaceLoader`]가 document thread 밖에서 읽습니다.
use super::fonts::FaceLoader;
use super::*;
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};
use stellar_core_types::{color::Color, ids::StableId, value::Transform2D};
use stellar_document::{
    modifier::ModifierStack,
    text::TextPayload,
    text_styles::{DocumentFontAsset, DocumentTextStyles},
};
use stellar_project::fonts::layout::{
    self, DocumentFonts, ParagraphOffsets, ShapedText, TextRequest,
};
use stellar_renderer_core::glyph::{
    AtlasConfig, EmptyReason, GlyphDraw, GlyphResolver, GlyphSource, ShelfGlyphAtlas,
};
use stellar_text::{
    caret::{self, Affinity, TextPosition},
    incremental::IncrementalTextLayout,
};

// 프로세스 안에서만 쓰는 동일 paint 식별자. wrap되면 새 식별자 발급을 중단합니다.
static NEXT_PAINT: AtomicU64 = AtomicU64::new(1);

/// glyph paint와 동일한 layout에서 가져온 caret과 줄 영역.
#[derive(Clone, Debug)]
pub struct DocumentText {
    /// 모양별 단 하나의 지역 좌표 경로.
    pub outlines: Vec<PathGeometry>,
    /// painter 순서의 pen 위치 및 outlines index.
    pub glyphs: Vec<(Vec2, u32)>,
    /// 새로 계산한 투영마다 고유합니다. 동일한 Arc를 재사용할 때만 같은 값입니다.
    pub paint_token: u64,
    /// 실제 줄 단위 picking 영역.
    pub lines: Vec<Rect>,
    /// 명시된 글자색.
    pub fill: Color,
    layout: TextLayout,
    offsets: Vec<ParagraphOffsets>,
}

/// `paint_token`은 셸 cache 식별자일 뿐 내용이 아니므로 비교에서 뺍니다.
impl PartialEq for DocumentText {
    fn eq(&self, other: &Self) -> bool {
        self.outlines == other.outlines
            && self.glyphs == other.glyphs
            && self.lines == other.lines
            && self.fill == other.fill
            && self.layout == other.layout
            && self.offsets == other.offsets
    }
}

impl Eq for DocumentText {}

impl DocumentText {
    /// Whether one of the displayed characters is missing.
    pub(in crate::canvas) fn has_missing_visible_glyph(&self, content: &str) -> bool {
        layout::has_missing_visible_glyph(&self.layout, content)
    }

    fn position(&self, offset: u32, affinity: Affinity) -> Option<TextPosition> {
        let index = self
            .offsets
            .partition_point(|p| p.start <= offset)
            .checked_sub(1)?;
        let paragraph = &self.offsets[index];
        Some(TextPosition {
            paragraph: index,
            offset: *paragraph.bytes.get((offset - paragraph.start) as usize)?,
            affinity,
        })
    }

    /// local 좌표에서 문서 Unicode scalar offset과 affinity를 구합니다.
    pub fn hit(&self, x: f32, y: f32) -> Option<(u32, bool)> {
        let unit = |v: f32| -> Option<TextUnit> {
            let n = (f64::from(v) * 64.).round();
            (n >= f64::from(i32::MIN) && n <= f64::from(i32::MAX))
                .then(|| TextUnit::from_raw(n as i32))
        };
        let hit = caret::hit_test(&self.layout, unit(x)?, unit(y)?)?.position;
        let p = self.offsets.get(hit.paragraph)?;
        Some((
            p.start
                .checked_add(u32::try_from(p.bytes.binary_search(&hit.offset).ok()?).ok()?)?,
            hit.affinity == Affinity::Upstream,
        ))
    }

    /// text box local caret rect. UTF-8/cluster 경계 내부는 거부합니다.
    pub fn caret_rect(&self, offset: u32, upstream: bool) -> Option<Rect> {
        let position = self.position(
            offset,
            if upstream {
                Affinity::Upstream
            } else {
                Affinity::Downstream
            },
        )?;
        let rect = caret::caret_position(&self.layout, &position).ok()?;
        Some(Rect::new(
            Vec2::new(px(rect.x), px(rect.top)).ok()?,
            Size2::new(0., px(rect.height)).ok()?,
        ))
    }
}
impl DocumentText {
    /// 문단 경계를 넘는 selection을 visual rect로 반환합니다.
    pub fn selection_rects(&self, start: u32, end: u32) -> Option<Vec<Rect>> {
        if start > end {
            return None;
        }
        let first = self.position(start, Affinity::Downstream)?;
        let last = self.position(end, Affinity::Upstream)?;
        let mut result = Vec::new();
        for i in first.paragraph..=last.paragraph {
            let from = if i == first.paragraph {
                first.offset
            } else {
                0
            };
            let to = if i == last.paragraph {
                last.offset
            } else {
                *self.offsets[i].bytes.last()?
            };
            for r in caret::selection_rects(&self.layout, i, from..to).ok()? {
                result.push(Rect::new(
                    Vec2::new(px(r.x), px(r.top)).ok()?,
                    Size2::new(px(r.width), px(r.height)).ok()?,
                ));
            }
        }
        Some(result)
    }
}

#[derive(Debug)]
pub(crate) struct FontCache {
    loader: Arc<FaceLoader>,
    registrations: BTreeMap<FontFileHash, DocumentFontAsset>,
    fonts: DocumentFonts,
    resolver: GlyphResolver,
    atlas: ShelfGlyphAtlas,
    /// 만들 때 본 loader의 버림 횟수([`FaceLoader::forgets`]).
    forgets: u64,
}

/// 테스트는 호출한 thread에서 바로 읽는 loader를 씁니다.
#[cfg(test)]
impl Default for FontCache {
    fn default() -> Self {
        Self::new(FaceLoader::inline())
    }
}

impl FontCache {
    pub(crate) fn new(loader: Arc<FaceLoader>) -> Self {
        Self {
            forgets: loader.forgets(),
            loader,
            registrations: BTreeMap::new(),
            fonts: DocumentFonts::default(),
            resolver: GlyphResolver::new(),
            atlas: ShelfGlyphAtlas::new(AtlasConfig::default()).expect("기본 atlas 설정"),
        }
    }

    /// 문서 style 표의 글꼴 등록에 맞춥니다. 등록이 바뀌었거나, loader가 그 뒤 읽은 결과를 버렸으면(프로젝트 신뢰 승인·
    /// 철회로 해석 위치 정책이 바뀜, ADR-0160 개정) 받아 둔 face를 모두 버리고 다시 받습니다. 그래서 신뢰를 철회한 창이
    /// 신뢰 아래 앱 안에서 연 face를 계속 쓰지 않습니다.
    pub(crate) fn sync_registrations(&mut self, styles: &DocumentTextStyles) {
        if self.registrations != styles.fonts || self.forgets != self.loader.forgets() {
            *self = Self {
                registrations: styles.fonts.clone(),
                ..Self::new(Arc::clone(&self.loader))
            };
        }
    }

    pub(crate) fn revision(&self) -> u64 {
        self.loader.revision()
    }

    pub(crate) fn layout_input(
        &mut self,
        root: &Path,
        id: StableId,
        payload: &TextPayload,
        table: &DocumentTextStyles,
        modifiers: Option<&ModifierStack>,
        engine: &mut IncrementalTextLayout,
    ) -> Option<(DocumentText, Size2, Transform2D)> {
        let (text, size, transform) = self.shape(root, payload, table, modifiers, engine, None)?;
        Some((self.paint(id, text)?, size, transform))
    }

    /// Resolve fonts and break lines without touching the drawing cache.
    pub(crate) fn shape(
        &mut self,
        root: &Path,
        payload: &TextPayload,
        table: &DocumentTextStyles,
        modifiers: Option<&ModifierStack>,
        engine: &mut IncrementalTextLayout,
        max_width: Option<TextUnit>,
    ) -> Option<(ShapedText, Size2, Transform2D)> {
        self.fonts.shape(
            self.loader.as_ref(),
            TextRequest {
                root,
                payload,
                table,
                modifiers,
                width: max_width.map(|unit| unit.raw()),
            },
            engine,
        )
    }

    fn paint(&mut self, id: StableId, text: ShapedText) -> Option<DocumentText> {
        let ShapedText {
            layout,
            offsets,
            fill,
            ..
        } = text;
        let key = TextLayoutKey::from_bytes(id.to_bytes());
        let geometry = CanvasTextGeometry::from_layout(key, &layout).ok()?;
        let (registry, faces) = self.fonts.loaded();
        let rasterizer = TextOutlineRasterizer { registry, faces };
        let mut glyphs = Vec::with_capacity(geometry.glyphs.len());
        let mut outlines = Vec::new();
        let mut indices: HashMap<GlyphKey, Option<u32>> = HashMap::new();
        for g in geometry.glyphs {
            if let Some(index) = indices.get(&g.key) {
                if let Some(index) = index {
                    glyphs.push((g.origin, *index));
                }
                continue;
            }
            let mut draw = self.resolver.resolve(&mut self.atlas, &g.key);
            if matches!(
                draw,
                GlyphDraw::Empty(EmptyReason::Pending) | GlyphDraw::Substitute { .. }
            ) {
                let image = rasterizer.rasterize(&g.key);
                self.resolver
                    .complete(&mut self.atlas, g.key.clone(), image);
                draw = self.resolver.resolve(&mut self.atlas, &g.key);
            }
            let index = match draw {
                GlyphDraw::Exact(GlyphSource::Outline(path)) => {
                    let index = u32::try_from(outlines.len()).ok()?;
                    outlines.push(path);
                    glyphs.push((g.origin, index));
                    Some(index)
                }
                // One glyph that cannot be drawn does not hide the whole Text.
                GlyphDraw::Empty(EmptyReason::NoInk | EmptyReason::Failed) => None,
                _ => return None,
            };
            indices.insert(g.key, index);
        }
        let paint_token = NEXT_PAINT
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .ok()?;
        Some(DocumentText {
            paint_token,
            outlines,
            glyphs,
            lines: geometry.line_rects,
            fill,
            layout,
            offsets,
        })
    }
}
