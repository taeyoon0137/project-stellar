//! Keep a set of hidden or recolored primitives in the stream. Switching
//! between this set and the original takes just the draw uniform. Moving
//! primitives use the same uniform for their translation, so the two modes
//! are exclusive. Additional fill colors use ordinary replacement geometry.

use super::super::abi::{BAND_VERTICES, STYLE_HIDDEN, STYLE_ORIGINAL, STYLE_TINT};
use super::{Entry, OutputColorPlan, SceneContent, SceneNode};
use crate::backend::{BackendError, BufferHandle, RendererBackend};
use crate::color::to_working;
use crate::output_color::OutputColor;
use stellar_scene::stack::PaintLayer;

const LIMIT: usize = 4096;

struct Mark {
    offset: u64,
    value: u8,
}

#[derive(Default)]
pub(super) struct Styles {
    stride: u32,
    active: Vec<Mark>,
    pending: Vec<Mark>,
    tint: Option<[f32; 4]>,
}

impl Styles {
    /// Only a fully validated selection can replace the active marks.
    pub(super) fn begin(&mut self, stride: u32) {
        self.stride = stride;
        self.pending.clear();
        self.tint = None;
    }

    fn mark(&mut self, first: u32, value: u8) {
        let end = (u64::from(first / BAND_VERTICES) + 1) * u64::from(self.stride);
        self.pending.push(Mark {
            offset: end - 1,
            value,
        });
    }

    pub(super) fn hide(&mut self, first: u32, entry: &Entry) -> bool {
        if self.pending.len() >= LIMIT {
            return false;
        }
        if entry.end > first {
            self.mark(first, STYLE_HIDDEN);
        }
        true
    }

    pub(super) fn repaint(
        &mut self,
        first: u32,
        entry: &Entry,
        node: &SceneNode,
        output: &OutputColorPlan,
    ) -> bool {
        if self.pending.len() >= LIMIT
            || !matches!(
                node.content(),
                SceneContent::Rect(_) | SceneContent::Path(_)
            )
            || !entry.same_geometry(node)
        {
            return false;
        }
        let (old, new) = (entry.node.paint().get(), node.paint().get());
        let ([PaintLayer::Fill(_)], [PaintLayer::Fill(after)]) =
            (old.layers.as_slice(), new.layers.as_slice())
        else {
            return false;
        };
        if old.opacity != new.opacity
            || old.blend != new.blend
            || old.shadows != new.shadows
            || old.layer_blur != new.layer_blur
        {
            return false;
        }
        if entry.end > first {
            let tint = to_working(output, OutputColor::from_paint(*after)).rgba;
            if *self.tint.get_or_insert(tint) != tint {
                return false;
            }
            self.mark(first, STYLE_TINT);
        }
        true
    }

    /// The two lists are ordered by byte offset. An unmarked frame uses
    /// the original headers with the uniform off, retaining the last set.
    pub(super) fn apply(
        &mut self,
        backend: &mut (impl RendererBackend + ?Sized),
        buffer: BufferHandle,
    ) -> Result<(usize, Option<[f32; 4]>), BackendError> {
        if self.pending.is_empty() {
            return Ok((0, None));
        }
        let mut count = 0;
        let mut old = self.active.iter().peekable();
        for next in &self.pending {
            while let Some(prior) = old.next_if(|p| p.offset < next.offset) {
                backend.update_buffer(buffer, prior.offset, &[STYLE_ORIGINAL])?;
                count += 1;
            }
            if old
                .next_if(|p| p.offset == next.offset)
                .is_some_and(|p| p.value == next.value)
            {
                continue;
            }
            backend.update_buffer(buffer, next.offset, &[next.value])?;
            count += 1;
        }
        for prior in old {
            backend.update_buffer(buffer, prior.offset, &[STYLE_ORIGINAL])?;
            count += 1;
        }
        std::mem::swap(&mut self.active, &mut self.pending);
        Ok((count, Some(self.tint.unwrap_or_default())))
    }
}
