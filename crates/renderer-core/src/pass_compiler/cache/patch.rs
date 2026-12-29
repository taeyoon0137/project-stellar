//! Same-camera edits can keep the pass graph, draw order and depth values.
//! Stage every change before touching the last plan. A frame already handed
//! to a consumer is immutable, even when its scene is no longer current.

use std::sync::Arc;
use stellar_scene::{SceneNode, ZOrder};

use super::{CompileReuse, LastPlan};
use crate::batching::batch_key;
use crate::clip_plan::{surface_extent, ClipPlan};
use crate::pass_compiler::{
    classify_with_clip, draws_content, has_compositing_effect, ClipMemo, CompileInput, DrawSource,
    FrameEnv, FramePlan, PassClass,
};

const MAX_EDITS: usize = 64;

fn child_at(parent: &SceneNode, z: ZOrder) -> Option<&Arc<SceneNode>> {
    let (mut lo, mut hi) = (0, parent.child_count());
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let node = parent.child(mid)?;
        match node.z().cmp(&z) {
            std::cmp::Ordering::Equal => return Some(node),
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
        }
    }
    None
}

fn draw_at(plan: &FramePlan, z: ZOrder) -> Option<(usize, usize)> {
    plan.passes.iter().enumerate().find_map(|(pass, p)| {
        let index = p
            .draws
            .binary_search_by(|draw| {
                if p.class == PassClass::Opaque {
                    z.cmp(&draw.z)
                } else {
                    draw.z.cmp(&z)
                }
            })
            .ok()?;
        Some((pass, index))
    })
}

impl LastPlan {
    /// The caller has matched the camera, visibility keys and compiler context.
    pub(super) fn patch(
        &mut self,
        input: &CompileInput<'_>,
        ordered: bool,
    ) -> Option<CompileReuse> {
        let [root] = self.roots.as_mut_slice() else {
            return None;
        };
        if input.snapshot.root_count() != 1
            || self.surface_format != input.surface_format
            || self.clear != input.clear
            || !self.plan.layers.is_empty()
            || !self.plan.effect_passes.is_empty()
        {
            return None;
        }
        let plan = Arc::get_mut(&mut self.plan)?;
        let current = input.snapshot.root(0)?;
        let (surface_width, surface_height) = surface_extent(input.viewport);
        let env = FrameEnv {
            viewport: input.viewport,
            surface_width,
            surface_height,
            clip_caps: input.clip_caps,
            visible: None,
        };
        let mut memo = ClipMemo::default();
        let mut pending = vec![(&*root, current)];
        let mut patches = Vec::new();
        let mut reuse = CompileReuse {
            reused_graph: true,
            ..CompileReuse::default()
        };
        let mut keep_batches = true;
        while let Some((old, node)) = pending.pop() {
            reuse.visited_nodes += 1;
            if reuse.visited_nodes > MAX_EDITS as u64
                || old.z() != node.z()
                || old.last_z() != node.last_z()
                || old.child_count() != node.child_count()
                || old.hit().visibility != node.hit().visibility
                || has_compositing_effect(old)
                || has_compositing_effect(node)
                || !node.paint().get().shadows.is_empty()
                || draws_content(old) != draws_content(node)
            {
                return None;
            }
            if old.has_projected_children() || node.has_projected_children() {
                // Never walk the children of a shifted container just to
                // establish that the whole z range is absent in both views.
                if !ordered || !old.known_effect_free() || !node.known_effect_free() {
                    return None;
                }
                let items = &input.visible?.items;
                let first = items.partition_point(|item| item.z < node.z());
                if items.get(first).is_some_and(|item| item.z <= node.last_z()) {
                    return None;
                }
                continue;
            }
            // Every changed child must correspond to the same ordered slot.
            // Shared chunks need neither a lookup nor a visit.
            let start = pending.len();
            let mut valid = true;
            node.child_list()
                .for_each_unshared(old.child_list(), |child| {
                    if !valid {
                        return;
                    }
                    let Some(previous) = child_at(old, child.z()) else {
                        valid = false;
                        return;
                    };
                    if !Arc::ptr_eq(previous, child) {
                        valid = pending.len() < MAX_EDITS;
                        pending.push((previous, child));
                    }
                });
            if !valid {
                return None;
            }
            reuse.reused_subtrees += (node.child_count() - (pending.len() - start)) as u64;
            if !draws_content(node) {
                continue;
            }
            let Some((pass, slot)) = draw_at(plan, node.z()) else {
                // An omitted draw might have been culled by its old clip.
                if old.clip() != node.clip() {
                    return None;
                }
                continue;
            };
            let p = &plan.passes[pass];
            let prior = &p.draws[slot];
            let (clip, exact) = env.clip(&mut memo, node, 0);
            if matches!(clip, ClipPlan::Culled | ClipPlan::Mask { .. })
                || classify_with_clip(node, input.viewport, exact) != prior.class
            {
                return None;
            }
            let mut draw = prior.clone();
            draw.source = DrawSource::Content(Arc::clone(node));
            draw.clip = clip;
            if let Some((target, _)) = self.batches.as_ref() {
                let key = batch_key(&draw, p.class, *target);
                keep_batches &= key == batch_key(prior, p.class, *target)
                    && (!key.clip.depends_on_clip_shapes() || old.clip() == node.clip());
            }
            patches.push((pass, slot, draw));
        }
        reuse.reused_draws = (plan.draw_count() - patches.len()) as u64;
        reuse.refreshed_draws = patches.len() as u64;
        for (pass, slot, draw) in patches {
            plan.passes[pass].draws[slot] = draw;
        }
        if !keep_batches {
            self.batches = None;
        }
        *root = Arc::clone(current);
        Some(reuse)
    }
}
