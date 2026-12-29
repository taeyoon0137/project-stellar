//! Text metrics and glyphs for a single immutable, resolved saved View.
//! The scene supplies the final payload. The export retains the exact fonts
//! used for layout, so writing a capture does no file I/O to resolve fonts.

use crate::core_types::{
    font::FontVariation,
    ids::StableId,
    value::{FiniteF32, Size2, Transform2D},
};
use crate::parser_isolation::{ParserFontCheck, ParserIsolation};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::{Arc, Mutex},
};
use stellar_document::{
    model::DocumentModel, modifier::ModifierStack, records::NodePayload, text::TextPayload,
};
use stellar_export::capture::FontRevision;
use stellar_export::text::{
    ExportFontFace, ExportTextSource, GlyphOutline, GlyphOutlineError, GlyphOutlineKey, GlyphRun,
    GlyphVariations, PlacedGlyph, RunSize, TextGlyphLayout,
};
use stellar_project::fonts::{
    glyph,
    layout::{has_missing_visible_glyph, DocumentFonts, SavedLayout, ShapedText, TextRequest},
};
use stellar_scene::{
    builder::{NodeInput, TextInput},
    document::{
        content_stack,
        inputs::scene_command,
        layout::engine::{
            intrinsic::{
                IntrinsicSize, MeasureError, MeasureRequest, TextIntrinsic, TextLayoutHook,
                TextLineLayout,
            },
            rounding::LayoutUnit,
        },
    },
    geometry::PathGeometry,
    node::TextLayoutKey,
};

const UNAVAILABLE: MeasureError = MeasureError {
    reason: "Text를 배치할 수 없습니다(style·글꼴)",
};

fn unit(px: f32) -> Result<LayoutUnit, MeasureError> {
    Ok(LayoutUnit::from_px(
        FiniteF32::new(px).map_err(|_| UNAVAILABLE)?,
    )?)
}

pub(super) struct Layout<'a> {
    root: &'a Path,
    model: &'a DocumentModel,
    check: ParserFontCheck,
    engine: Mutex<SavedLayout>,
}

impl<'a> Layout<'a> {
    pub(super) fn new(root: &'a Path, model: &'a DocumentModel, parsers: &ParserIsolation) -> Self {
        Self {
            root,
            model,
            check: ParserFontCheck::new(parsers.clone()),
            engine: Mutex::default(),
        }
    }

    fn stored(&self, id: StableId) -> Result<&TextPayload, MeasureError> {
        match self.model.payload(id) {
            Some(NodePayload::Text(text)) => Ok(text),
            _ => Err(UNAVAILABLE),
        }
    }

    fn shape(
        &self,
        payload: &TextPayload,
        modifiers: Option<&ModifierStack>,
        width: Option<LayoutUnit>,
    ) -> Option<(ShapedText, Size2, Transform2D)> {
        self.engine.lock().ok()?.shape(
            TextRequest {
                root: self.root,
                payload,
                table: &self.model.definition().text_styles,
                modifiers,
                width: width.map(|w| w.raw()),
            },
            &self.check,
        )
    }

    fn minimum(&self, id: StableId, payload: &TextPayload) -> Result<LayoutUnit, MeasureError> {
        let stack = content_stack(id, self.model.modifier_stack(id));
        let (text, ..) = self
            .shape(payload, stack.as_ref(), Some(LayoutUnit::ZERO))
            .ok_or(UNAVAILABLE)?;
        unit(
            text.min_content_width(payload.content())
                .ok_or(UNAVAILABLE)?,
        )
    }

    fn lines(
        &self,
        id: StableId,
        payload: &TextPayload,
        width: Option<LayoutUnit>,
    ) -> Result<TextLineLayout, MeasureError> {
        let stack = content_stack(id, self.model.modifier_stack(id));
        let (text, size, _) = self
            .shape(payload, stack.as_ref(), width)
            .ok_or(UNAVAILABLE)?;
        Ok(TextLineLayout {
            width: unit(size.width())?,
            height: unit(size.height())?,
            first_baseline: text.first_baseline().map(unit).transpose()?,
        })
    }
}

impl TextLayoutHook for Layout<'_> {
    fn measure_resolved(
        &self,
        request: &MeasureRequest,
        _: &TextIntrinsic,
        content: &str,
    ) -> Result<IntrinsicSize, MeasureError> {
        let id = request.node;
        let payload = self
            .stored(id)?
            .replacing_content(content)
            .map_err(|_| UNAVAILABLE)?;
        request.measure_text(
            || self.minimum(id, &payload),
            |width| self.lines(id, &payload, width),
        )
    }

    fn min_content_width(
        &self,
        id: StableId,
        _: &TextIntrinsic,
    ) -> Result<LayoutUnit, MeasureError> {
        self.minimum(id, self.stored(id)?)
    }

    fn layout(
        &self,
        id: StableId,
        _: &TextIntrinsic,
        width: Option<LayoutUnit>,
    ) -> Result<TextLineLayout, MeasureError> {
        self.lines(id, self.stored(id)?, width)
    }
}

/// One layout pass. A second request for a node can replace its unconstrained
/// measurement with its final wrapped lines.
#[derive(Default)]
pub(super) struct Drawing {
    pub selected: Option<(String, usize)>,
    layouts: BTreeMap<TextLayoutKey, Arc<TextGlyphLayout>>,
    warnings: BTreeMap<StableId, &'static str>,
}

impl Drawing {
    pub(super) fn hook<'a>(
        &'a mut self,
        layout: &'a Layout<'_>,
        inspect: Option<StableId>,
    ) -> impl FnMut(
        StableId,
        &TextPayload,
        Option<&ModifierStack>,
        bool,
        Option<f32>,
    ) -> Option<TextInput>
           + 'a {
        move |id, payload, modifiers, locked, width| {
            let width = width.map(unit).transpose().ok()?;
            let (text, size, transform) = layout.shape(payload, modifiers, width)?;
            let key = TextLayoutKey::from_bytes(id.to_bytes());
            if has_missing_visible_glyph(&text.layout, payload.content()) {
                self.warnings.insert(id, "missing-glyph");
            } else if text.fallback {
                self.warnings.insert(id, "font-fallback");
            }
            if inspect == Some(id) {
                self.selected = Some((payload.content().to_string(), text.layout.lines.len()));
            } else if inspect.is_none() {
                self.layouts.insert(key, Arc::new(glyphs(&text)?));
            }
            let mut node = NodeInput::new(id, transform);
            node.locked = locked;
            Some(TextInput {
                node,
                size,
                layout: key,
            })
        }
    }

    pub(super) fn finish(
        self,
        layout: Layout<'_>,
        revision: FontRevision,
        issues: &mut Vec<String>,
    ) -> CapturedText {
        for (id, code) in self.warnings {
            let message = if code == "missing-glyph" {
                "글꼴에 없는 문자가 있습니다"
            } else {
                "지정한 글꼴을 읽지 못해 기본 글꼴을 사용했습니다"
            };
            issues.push(format!("{code}: node {id} {message}"));
        }
        CapturedText {
            revision,
            fonts: layout
                .engine
                .into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .into_fonts(),
            layouts: self.layouts,
            outlines: Mutex::default(),
        }
    }
}

fn glyphs(text: &ShapedText) -> Option<TextGlyphLayout> {
    let mut result = TextGlyphLayout::default();
    let mut previous = None;
    for line in &text.layout.lines {
        let runs = text.layout.runs.get(line.paragraph)?;
        for glyph in &line.glyphs {
            let current = (line.paragraph, glyph.run);
            if previous != Some(current) {
                let run = runs.get(glyph.run)?;
                let face = run.face.as_ref()?;
                result.runs.push(GlyphRun {
                    font: ExportFontFace::new(face.file_hash(), face.face_index()),
                    size: RunSize::from_sixty_fourths(u32::try_from(run.size.raw()).ok()?).ok()?,
                    variations: GlyphVariations::new(
                        face.variations().iter().map(|v| (v.tag, v.value.get())),
                    )
                    .ok()?,
                    fill: Some(text.fill),
                    glyphs: Vec::new(),
                });
                previous = Some(current);
            }
            result.runs.last_mut()?.glyphs.push(PlacedGlyph {
                glyph: glyph.glyph.raw(),
                x: glyph.x.checked_add(glyph.x_offset).ok()?.raw(),
                y: glyph.baseline.checked_sub(glyph.y_offset).ok()?.raw(),
            });
        }
    }
    Some(result)
}

/// Shared between preflight, the SVG writer and the PNG worker for this capture only.
pub(crate) struct CapturedText {
    revision: FontRevision,
    fonts: DocumentFonts,
    layouts: BTreeMap<TextLayoutKey, Arc<TextGlyphLayout>>,
    outlines: Mutex<OutlineCache>,
}

#[derive(Default)]
struct OutlineCache {
    entries: HashMap<GlyphOutlineKey, Result<GlyphOutline, GlyphOutlineError>>,
    commands: usize,
}

impl CapturedText {
    fn outline(&self, key: &GlyphOutlineKey) -> Result<GlyphOutline, GlyphOutlineError> {
        let face = self
            .fonts
            .face(key.font.file_hash(), key.font.face_index())
            .ok_or(GlyphOutlineError::FontUnavailable)?;
        let axes = key
            .variations
            .axes()
            .map(|(tag, v)| {
                Ok(FontVariation {
                    tag,
                    value: FiniteF32::new(v).map_err(|_| GlyphOutlineError::Malformed)?,
                })
            })
            .collect::<Result<Vec<_>, GlyphOutlineError>>()?;
        let path = match glyph::outline(face, &axes, key.glyph, key.size.sixty_fourths()) {
            Ok(path) if path.is_empty() => return Ok(GlyphOutline::Empty),
            Ok(path) => path,
            Err(glyph::OutlineError::Unavailable) => return Ok(GlyphOutline::NoOutline),
            Err(_) => return Err(GlyphOutlineError::Malformed),
        };
        PathGeometry::new(path.into_iter().map(scene_command).collect())
            .map(GlyphOutline::Path)
            .map_err(|_| GlyphOutlineError::Malformed)
    }
}

impl ExportTextSource for CapturedText {
    fn glyph_layout(
        &self,
        layout: TextLayoutKey,
        fonts: FontRevision,
    ) -> Option<Arc<TextGlyphLayout>> {
        if fonts != self.revision {
            return None;
        }
        self.layouts.get(&layout).cloned()
    }

    fn glyph_outline(
        &self,
        key: &GlyphOutlineKey,
        fonts: FontRevision,
    ) -> Result<GlyphOutline, GlyphOutlineError> {
        if fonts != self.revision {
            return Err(GlyphOutlineError::FontUnavailable);
        }
        let mut outlines = self
            .outlines
            .lock()
            .map_err(|_| GlyphOutlineError::Malformed)?;
        if let Some(outline) = outlines.entries.get(key) {
            return outline.clone();
        }
        let outline = self.outline(key);
        // Limit retention across preflight and writing. A miss always renders in full.
        let commands = match &outline {
            Ok(GlyphOutline::Path(path)) => path.commands().len(),
            _ => 0,
        };
        if outlines.entries.len() < 4096 && outlines.commands + commands <= 131_072 {
            outlines.commands += commands;
            outlines.entries.insert(key.clone(), outline.clone());
        }
        outline
    }
}
