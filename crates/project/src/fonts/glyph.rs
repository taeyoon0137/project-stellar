//! Unhinted glyph outlines in logical pixels, shared by canvas and export.

use super::layout::DocumentFonts;
use stellar_core_types::font::{FontFileHash, FontVariation};
use stellar_document::path::{quadratic_to_cubic, PathCommand};
pub use stellar_text::outline::OutlineError;
use stellar_text::{
    font_runs::FaceSource,
    outline::OutlineElement,
    registry::{FontFaceKey, FontRegistry},
    shaping::{FontFace, GlyphId},
    units::FontSize,
};

impl DocumentFonts {
    /// Find the exact face used by this layout. Never reopen a file during rendering.
    pub fn face(&self, hash: FontFileHash, index: u32) -> Option<&FontFace> {
        let (registry, faces) = self.loaded();
        let handle = registry.lookup(FontFaceKey::new(hash, index))?;
        faces.face(handle).filter(|face| face.face_index() == index)
    }
}

/// Convert an outline at the shaping coordinates to the common cubic path representation.
/// Empty outlines (e.g. a space) are valid. The font size is in 1/64 px.
pub fn outline(
    face: &FontFace,
    axes: &[FontVariation],
    glyph: u32,
    size: u32,
) -> Result<Vec<PathCommand>, OutlineError> {
    let instance;
    let face = if face.variations() == axes {
        face
    } else {
        instance = face.with_variations(axes);
        &instance
    };
    let size = FontSize::from_raw(i32::try_from(size).map_err(|_| OutlineError::Invalid)?)
        .map_err(|_| OutlineError::Invalid)?;
    let elements = face.glyph_outline(GlyphId::new(glyph), size)?;
    let mut pen = None;
    elements
        .into_iter()
        .map(|element| {
            Ok(match element {
                OutlineElement::Move(to) => {
                    pen = Some(to);
                    PathCommand::MoveTo(to)
                }
                OutlineElement::Line(to) => {
                    pen = Some(to);
                    PathCommand::LineTo(to)
                }
                OutlineElement::Quad(control, to) => {
                    let from = pen.replace(to).ok_or(OutlineError::Invalid)?;
                    quadratic_to_cubic(from, control, to).map_err(|_| OutlineError::Invalid)?
                }
                OutlineElement::Cubic(c1, c2, to) => {
                    pen = Some(to);
                    PathCommand::CubicTo { c1, c2, to }
                }
                OutlineElement::Close => {
                    pen = None;
                    PathCommand::Close
                }
            })
        })
        .collect()
}
