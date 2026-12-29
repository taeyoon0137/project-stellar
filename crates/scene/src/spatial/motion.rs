//! Visibility for one translated subtree. The stationary list stays in
//! world coordinates. Only the moving list is queried in its base pose,
//! with a margin for neighboring positions. Materialize nodes after both
//! the translated inner clips and the fixed ancestor clips accept a hit.

use super::{Aabb, Arc, DrawList, SceneNode, SceneSpatialIndex, SpatialIndex, ZOrder};
use crate::node::Visibility;
use crate::visibility::{
    clip_shape_world_bounds, clip_world_bounds, select_candidates, ClipBounds, DrawItem,
};

#[derive(Clone, Debug)]
pub(super) struct MotionWindow {
    base: Arc<SceneNode>,
    viewport: Aabb,
    fixed: DrawList,
    split: usize,
    fixed_paint: Vec<u32>,
    outer: Option<Aabb>,
    area: Aabb,
    moving: Vec<Item>,
}

#[derive(Clone, Debug)]
struct Item {
    z: ZOrder,
    bounds: Aabb,
    covered: Option<Aabb>,
    hidden: bool,
    paint: bool,
    // One-based child index. Zero denotes the group itself.
    slot: u32,
}

impl MotionWindow {
    fn prepare(index: &SceneSpatialIndex, base: &Arc<SceneNode>, viewport: Aabb) -> Self {
        let outer = match clip_world_bounds(base.clip()) {
            ClipBounds::Unclipped => Some(viewport),
            ClipBounds::Bounded(clip) => viewport.intersection(&clip),
            ClipBounds::Empty => None,
        };
        let mut candidates = Vec::new();
        index.index.query_rect(&viewport, &mut candidates);
        candidates.retain(|&z| z < base.z() || z > base.last_z());
        let fixed = select_candidates(index, viewport, candidates);
        let split = fixed.items.partition_point(|item| item.z < base.z());
        Self {
            base: Arc::clone(base),
            viewport,
            fixed_paint: fixed
                .items
                .iter()
                .enumerate()
                .filter_map(|(i, item)| {
                    (item.z != ZOrder(1) && item.node.draws_content()).then_some(i as u32)
                })
                .collect(),
            fixed,
            split,
            outer,
            area: viewport,
            moving: Vec::new(),
        }
    }

    fn collect(&mut self, index: &SceneSpatialIndex, query: Aabb) -> Option<()> {
        let padding = self.viewport.width().min(self.viewport.height()) * 0.25;
        self.area = query.expanded(padding);
        let mut keys = Vec::new();
        index.index.query_rect(&self.area, &mut keys);
        keys.retain(|&z| z >= self.base.z() && z <= self.base.last_z());
        keys.sort_unstable();
        // Both lists are in the same immutable coordinate space. A pan
        // across the margin typically adds only a thin strip of new keys.
        let mut retained = std::mem::replace(&mut self.moving, Vec::with_capacity(keys.len()))
            .into_iter()
            .peekable();
        let depth = self.base.clip().depth();
        let mut last = None;
        for z in keys {
            while retained.peek().is_some_and(|item| item.z < z) {
                retained.next();
            }
            if retained.peek().is_some_and(|item| item.z == z) {
                self.moving.push(retained.next()?);
                continue;
            }
            let bounds = index.index.bounds_of(z)?;
            let node = index.base_node(z)?;
            if self.outer.is_none() {
                // Keep precise candidate counts without finding paths or
                // intersecting inner clips when an ancestor rejects the view.
                self.moving.push(Item {
                    z,
                    bounds,
                    covered: None,
                    slot: 0,
                    hidden: node.hit().visibility == Visibility::Hidden,
                    paint: node.draws_content(),
                });
                continue;
            }
            let mut covered = Some(bounds);
            for clip in node
                .clip()
                .iter_inner_first()
                .take(node.clip().depth().checked_sub(depth)?)
            {
                if !SceneNode::exact_clip(clip) {
                    return None;
                }
                covered = covered?.intersection(&clip_shape_world_bounds(clip)?);
                if covered.is_none() {
                    break;
                }
            }
            let slot = if z == self.base.z() {
                0
            } else {
                if last.is_none_or(|(_, end)| z > end) {
                    let slot = self.base.slot_covering(z)?;
                    last = Some((slot, self.base.child(slot)?.last_z()));
                }
                u32::try_from(last?.0 + 1).ok()?
            };
            self.moving.push(Item {
                z,
                bounds,
                covered,
                slot,
                hidden: node.hit().visibility == Visibility::Hidden,
                paint: node.draws_content(),
            });
        }
        Some(())
    }

    // The root may be path-copied on every move. Check all state used by
    // culling before exchanging its reference. Every other stationary
    // change invalidates the fixed list.
    pub(super) fn refresh(&mut self, old: Option<&Arc<SceneNode>>, node: &Arc<SceneNode>) -> bool {
        let Some(old) = old else { return false };
        if node.z() != ZOrder(1)
            || node.last_z() != old.last_z()
            || node.hit().visibility != old.hit().visibility
            || node.world_render_bounds() != old.world_render_bounds()
            || node.clip() != old.clip()
        {
            return false;
        }
        if let Some(first) = self
            .fixed
            .items
            .first_mut()
            .filter(|item| item.z == node.z())
        {
            first.node = Arc::clone(node);
        }
        true
    }

    pub(super) fn draw(
        cache: &mut Option<Self>,
        index: &SceneSpatialIndex,
        viewport: Aabb,
    ) -> Option<(DrawList, Vec<u32>)> {
        if index.moved.len() != 1 || index.max_z > 262_144 {
            return None;
        }
        let group = index.moved.values().next()?;
        let (base, _, dx, dy) = group.translation()?;
        let query = viewport.translated(-dx, -dy).expanded(1.0);
        let fresh = !cache
            .as_ref()
            .is_some_and(|view| Arc::ptr_eq(base, &view.base) && view.viewport == viewport);
        if fresh {
            *cache = Some(Self::prepare(index, base, viewport));
        }
        let view = cache.as_mut()?;
        if fresh || view.area.intersection(&query) != Some(query) {
            view.collect(index, query)?;
        }
        let mut stats = view.fixed.stats;
        let mut items = Vec::with_capacity(view.fixed.items.len() + view.moving.len());
        items.extend_from_slice(&view.fixed.items[..view.split]);
        let mut paint = Vec::with_capacity(view.fixed_paint.len() + view.moving.len());
        // The stationary root may have been replaced since the window was prepared.
        if items
            .first()
            .is_some_and(|i| i.z == ZOrder(1) && i.node.draws_content())
        {
            paint.push(0);
        }
        let split = view.fixed_paint.partition_point(|&i| i < view.split as u32);
        paint.extend_from_slice(&view.fixed_paint[..split]);
        let mut previous = None;
        for item in &view.moving {
            if !item.bounds.translated(dx, dy).intersects(&viewport) {
                continue;
            }
            stats.candidates += 1;
            if item.hidden {
                stats.hidden += 1;
                continue;
            }
            let visible = item
                .covered
                .zip(view.outer)
                .and_then(|(inner, outer)| inner.translated(dx, dy).intersection(&outer));
            let Some(visible_bounds) = visible else {
                stats.clipped += 1;
                continue;
            };
            let mut node = if item.slot > 0 {
                let slot = item.slot as usize - 1;
                if previous.is_none_or(|(last, _)| slot != last) {
                    previous = Some((slot, group.child(slot)?));
                }
                previous?.1
            } else {
                group
            };
            while node.z() != item.z {
                node = node.child_covering(item.z)?;
            }
            if item.paint {
                paint.push(items.len() as u32);
            }
            items.push(DrawItem {
                z: item.z,
                node: Arc::clone(node),
                visible_bounds,
            });
        }
        items.extend_from_slice(&view.fixed.items[view.split..]);
        let extra = (items.len() - view.fixed.items.len()) as u32;
        paint.extend(view.fixed_paint[split..].iter().map(|i| i + extra));
        Some((DrawList { items, stats }, paint))
    }
}
