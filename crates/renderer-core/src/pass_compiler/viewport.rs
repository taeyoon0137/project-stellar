//! Viewport-only work for a frame without compositing boundaries. Record
//! actual snapshot candidates, including those rejected by an initial clip.
//! The caller checks the immutable roots and compile context. Any new z
//! outside the captured visibility set goes back through the tree walk.

use std::sync::Arc;

use stellar_scene::stack::{Opacity, SceneBlendMode};
use stellar_scene::visibility::DrawList;
use stellar_scene::{SceneNode, ZOrder};

use super::{
    device_rect_aligned, effects, surface_extent, ClipMemo, ClipPlan, CompileInput, DrawSink,
    DrawSource, FrameEnv, FramePlan, MainDraws, PassClass, PlannedDraw, PrimitiveClass,
    ZMembership,
};
use crate::clip_plan::{exact_pan, PanClip};

/// When the target and pass structure stay fixed, only the visible
/// draws and their depth indices change. The compiler checks the camera
/// size, attachment format and clear color before offering this frame.
pub(super) struct Resolved {
    pub(super) draws: MainDraws,
    pub(super) count: u64,
    plain: bool,
}

impl Resolved {
    pub(super) fn refresh(&mut self, plan: &mut FramePlan, plain_effects: bool) -> bool {
        let [opaque, transparent] = plan.passes.as_mut_slice() else {
            return false;
        };
        if !self.plain
            || !self.draws.opaque.is_empty()
            || self.draws.transparent.is_empty()
            || opaque.class != PassClass::Opaque
            || transparent.class != PassClass::Transparent
            || !plan.layers.is_empty()
            || !plan.effect_passes.is_empty()
        {
            return false;
        }
        // Both passes unconditionally bind the same attachments. Without
        // shadows, masks or compositing, there are no draw-dependent reads.
        opaque.draws.clear();
        transparent.draws = std::mem::take(&mut self.draws.transparent);
        plan.blend_diagnostics.clear();
        plan.effect_diagnostics.clear();
        // A plain pass depends only on its ID and consecutive depth indices.
        // Camera changes can alter the suffix length, never the retained prefix.
        let count = transparent.draws.len();
        let keep = if plain_effects {
            plan.draw_effects.len().min(count)
        } else {
            0
        };
        plan.draw_effects.truncate(keep);
        if keep < count {
            plan.draw_effects
                .extend(effects::transparent_effects(transparent.pass, count).skip(keep));
        }
        true
    }
}

#[derive(Debug)]
struct Candidate {
    node: Arc<SceneNode>,
    z: ZOrder,
    opaque: bool,
    clip: Option<usize>,
}

#[derive(Debug)]
pub(super) struct Candidates {
    shadow_free: bool,
    covered: ZMembership,
    draws: Vec<Candidate>,
    clips: Vec<PanClip>,
    recent: [Option<(usize, Option<usize>)>; 4],
    next: usize,
}

// A stencil clip is always transparent. Only its scissor can change
// while the same immutable indices are active for this draw.
fn refresh_stencil(old: &mut ClipPlan, next: &ClipPlan) -> bool {
    match (old, next) {
        (
            ClipPlan::Stencil {
                clips: a, scissor, ..
            },
            ClipPlan::Stencil {
                clips: b,
                scissor: current,
                ..
            },
        ) if Arc::ptr_eq(a, b) => {
            *scissor = *current;
            true
        }
        _ => false,
    }
}

impl Candidates {
    pub(super) fn new(visible: &DrawList) -> Self {
        Self {
            shadow_free: true,
            covered: ZMembership::of(visible, visible.items.iter().map(|item| item.z).max()),
            draws: Vec::new(),
            clips: Vec::new(),
            recent: [None; 4],
            next: 0,
        }
    }

    pub(super) fn push(&mut self, node: &Arc<SceneNode>, opaque: bool) {
        self.shadow_free &= node.paint().get().shadows.is_empty();
        let addr = node.clip().storage_addr();
        let clip =
            if let Some((_, index)) = self.recent.iter().flatten().find(|(key, _)| *key == addr) {
                *index
            } else {
                let index = PanClip::new(node.clip()).map(|prepared| {
                    let index = self.clips.len();
                    self.clips.push(prepared);
                    index
                });
                self.recent[self.next] = Some((addr, index));
                self.next = (self.next + 1) % self.recent.len();
                index
            };
        self.draws.push(Candidate {
            clip,
            node: Arc::clone(node),
            z: node.z(),
            opaque,
        });
    }

    pub(super) fn resolve<const REUSE: bool>(
        &self,
        input: &CompileInput<'_>,
        prior: Option<&mut FramePlan>,
    ) -> Option<Resolved> {
        let visible = input.visible?;
        let present = match &self.covered {
            ZMembership::Bits(covered) => {
                // Check coverage and collect membership in one pass.
                let mut bits = vec![0; covered.len()];
                for item in &visible.items {
                    let word = usize::try_from(item.z.0 / 64).ok()?;
                    let bit = 1u64 << (item.z.0 % 64);
                    if *covered.get(word)? & bit == 0 {
                        return None;
                    }
                    bits[word] |= bit;
                }
                ZMembership::Bits(bits)
            }
            ZMembership::Set(_) => {
                if !visible
                    .items
                    .iter()
                    .all(|item| self.covered.contains(item.z))
                {
                    return None;
                }
                ZMembership::of(visible, None)
            }
        };
        let (surface_width, surface_height) = surface_extent(input.viewport);
        let env = FrameEnv {
            viewport: input.viewport,
            surface_width,
            surface_height,
            clip_caps: input.clip_caps,
            visible: None,
        };
        let offset = exact_pan(input.viewport);
        let mut memo = ClipMemo::default();
        let mut out = MainDraws {
            opaque: Vec::new(),
            transparent: Vec::with_capacity(self.draws.len().min(visible.items.len())),
        };
        let mut count = 0;
        let mut plain = self.shadow_free;
        // Siblings often share an immutable clip. Borrow its computed
        // scissor and indices from the last transparent draw.
        let mut last_transparent = None;
        // Only an unshared, transparent-only frame can yield its references.
        // Its graph is still available if a new pass needs full assembly.
        let mut previous = prior
            .and_then(|plan| plan.passes.last_mut())
            .map(|pass| std::mem::take(&mut pass.draws))
            .unwrap_or_default()
            .into_iter();
        for item in &self.draws {
            if !present.contains(item.z) {
                continue;
            }
            count += 1;
            while REUSE
                && previous
                    .as_slice()
                    .first()
                    .is_some_and(|old| old.z < item.z)
            {
                previous.next();
            }

            let mut old = if REUSE
                && previous
                    .as_slice()
                    .first()
                    .is_some_and(|old| Arc::ptr_eq(old.source.node(), &item.node))
            {
                previous.next()
            } else {
                None
            };
            let (clip, exact) = match (offset, item.clip) {
                (_, Some(index)) if last_transparent.is_some_and(|(i, _)| i == index) => {
                    let latest = &out.transparent.last()?.clip;
                    if old
                        .as_mut()
                        .is_some_and(|draw| refresh_stencil(&mut draw.clip, latest))
                    {
                        let mut draw = old?;
                        draw.depth = out.next_depth().ok()?;
                        out.transparent.push(draw);
                        continue;
                    }
                    (latest.clone(), last_transparent?.1)
                }
                (Some(delta), Some(index)) => {
                    self.clips[index].shifted(delta, surface_width, surface_height, input.clip_caps)
                }
                (None, Some(index)) => self.clips[index]
                    .scaled(
                        input.viewport,
                        surface_width,
                        surface_height,
                        input.clip_caps,
                    )
                    .unwrap_or_else(|| env.clip(&mut memo, &item.node, 0)),
                (_, None) => env.clip(&mut memo, &item.node, 0),
            };
            if clip == ClipPlan::Culled {
                continue;
            }
            plain &= !matches!(clip, ClipPlan::Mask { .. });
            let class = if item.opaque && exact && device_rect_aligned(&item.node, input.viewport) {
                PrimitiveClass::Opaque
            } else {
                PrimitiveClass::Transparent
            };
            if class == PrimitiveClass::Transparent {
                last_transparent = item.clip.map(|i| (i, exact));
            }
            out.push(PlannedDraw {
                z: item.z,
                depth: out.next_depth().ok()?,
                class,
                source: old.map_or_else(
                    || DrawSource::Content(Arc::clone(&item.node)),
                    |old| old.source,
                ),
                opacity: Opacity::OPAQUE,
                blend: SceneBlendMode::Normal,
                clip,
            });
        }
        Some(Resolved {
            draws: out,
            count,
            plain,
        })
    }
}
