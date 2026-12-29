//! Rebase a translated subtree to the same geometry on every frame. Only
//! the translation is dynamic. The caller supplies immutable scene evidence,
//! never a frame number or a best-effort match on document IDs.

use super::{Arc, SceneNode, Transform2D, TranslationSource};

#[derive(Default)]
pub(super) struct Translation {
    pub source: Option<TranslationSource>,
    offset: Option<[f32; 2]>,
}

impl Translation {
    pub(super) fn new(source: Option<TranslationSource>) -> Self {
        Self {
            source,
            offset: None,
        }
    }

    /// The canvas shaders use the otherwise unused tint for the second
    /// offset. The first offset remains the regular viewport translation.
    pub(super) fn offset(&self) -> [f32; 2] {
        self.offset.unwrap_or_default()
    }

    pub(super) fn resolve<'a>(
        &mut self,
        node: &'a Arc<SceneNode>,
    ) -> Option<(&'a Arc<SceneNode>, Option<usize>)> {
        let Some((base, depth)) = self.source.and_then(|source| source(node)) else {
            return Some((node, None));
        };
        let position = |transform: Transform2D| {
            let (a, b, c, d, x, y) = transform.components();
            ((a, b, c, d) == (1.0, 0.0, 0.0, 1.0)).then_some((x, y))
        };
        let (old_x, old_y) = position(base.world_transform())?;
        let (x, y) = position(node.world_transform())?;
        let delta = [x - old_x, y - old_y];
        if node.z() != base.z() || node.source() != base.source() {
            return None;
        }
        if let Some(offset) = self.offset {
            if offset != delta {
                return None;
            }
        } else {
            if delta
                .into_iter()
                .any(|v| v.abs() > 32767.0 || (v * 64.0).fract() != 0.0)
            {
                return None;
            }
            self.offset = Some(delta);
        }
        Some((base, Some(depth)))
    }
}
