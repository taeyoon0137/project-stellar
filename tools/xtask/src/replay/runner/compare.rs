//! Full replay comparisons stay outside measured runs.
use super::*;
use stellar_scene::narrow_phase::hit_test_view_narrow;
use stellar_scene::spatial::SpatialIndex;
use stellar_scene::visibility::world_to_view;
use stellar_scene::ZOrder;

pub(super) fn check_index(
    index: &SceneSpatialIndex,
    reference: &SceneSpatialIndex,
    nodes: u64,
) -> Result<(), String> {
    if index.len() != reference.len() || index.unindexed_count() != reference.unindexed_count() {
        return Err("spatial index counts differ".into());
    }
    let (actual, expected) = (index.index(), reference.index());
    for z in (1..=nodes).map(ZOrder) {
        let bounds = expected.bounds_of(z);
        if actual.bounds_of(z) != bounds
            || index.node(z).and_then(|n| n.world_render_bounds()) != bounds
            || index.node(z).map(|n| n.source()) != reference.node(z).map(|n| n.source())
        {
            return Err(format!("spatial index differs at z {}", z.0));
        }
    }
    Ok(())
}

/// Keep pointer locations fixed when the target moves or disappears. In
/// particular, the first card is one of the visibility patches in a Variant.
pub(super) struct Probes {
    points: Vec<Vec2>,
    card: Option<StableId>,
    card_z: Option<ZOrder>,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct HitCounts {
    /// Narrow-phase queries compared with a fresh spatial index.
    pub queries: u64,
    /// Measured frames with the first card in the hit stack at its center.
    pub card_hits: u64,
    /// Measured frames with the first card absent at the same point.
    pub card_misses: u64,
    /// Frames with a hit at the card's current projected center.
    pub current_hits: u64,
    /// Frames drawing the first card or its contents. A layout frame
    /// can be transparent and have no draw of its own.
    pub drawn: u64,
}

impl Probes {
    pub(super) fn new(pipeline: &Pipeline, first: Option<StableId>) -> Result<Self, String> {
        let viewport = pipeline.viewport()?;
        let mut points = Vec::new();
        let mut card = None;
        let container = pipeline.property.as_ref().map(|(t, _)| t.container);
        for target in [first, container].into_iter().flatten() {
            let Some(b) = pipeline.source.world_bounds(SceneKey::node(target), None) else {
                continue;
            };
            let x = b.min_x() + b.width() * 0.5;
            let y = b.min_y() + b.height() * 0.5;
            for x in [x, b.min_x() + 0.5, b.max_x() + 0.5] {
                let world = Vec2::new(x, y).map_err(|_| "invalid replay probe")?;
                let point = world_to_view(&viewport, world).ok_or("invalid replay viewport")?;
                if points.is_empty() && Some(target) == first {
                    card = first;
                }
                if !points.contains(&point) {
                    points.push(point);
                }
            }
        }
        points.push(
            Vec2::new(pipeline.size.width() * 0.5, pipeline.size.height() * 0.5)
                .map_err(|_| "invalid viewport center")?,
        );
        let card_z = card.and_then(|id| {
            pipeline
                .scene
                .snapshot()
                .iter_preorder()
                .find(|node| node.source() == id)
                .map(|node| node.z())
        });
        Ok(Self {
            points,
            card,
            card_z,
        })
    }

    pub(super) fn check(
        &self,
        pipeline: &Pipeline,
        input: &ReplayInput,
        plan: &FramePlan,
        counts: &mut HitCounts,
    ) -> Result<(), String> {
        let full = pipeline
            .reference
            .as_ref()
            .ok_or("missing reference index")?;
        let viewport = pipeline.viewport()?;
        let current = if let Some(z) = self.card_z {
            let node = full
                .node(z)
                .filter(|n| Some(n.source()) == self.card)
                .ok_or("first card missing from reference")?;
            let rect = node.layout_rect();
            let center = Vec2::new(
                rect.origin().x() + rect.size().width() * 0.5,
                rect.origin().y() + rect.size().height() * 0.5,
            )
            .map_err(|_| "invalid card center")?;
            let world = node
                .world_transform()
                .apply(center)
                .map_err(|_| "invalid card transform")?;
            let drawn = plan
                .passes
                .iter()
                .flat_map(|pass| &pass.draws)
                .any(|draw| (z..=node.last_z()).contains(&draw.z));
            if node.hit().visibility == stellar_scene::node::Visibility::Hidden
                && (drawn
                    || pipeline
                        .layer
                        .handles()
                        .iter()
                        .any(|h| h.target == node.source()))
            {
                return Err("hidden card retained a draw or selection handle".into());
            }
            if pipeline.measuring && drawn {
                counts.drawn += 1;
            }
            world_to_view(&viewport, world)
        } else {
            None
        };
        let cursor = match *input {
            ReplayInput::Down { x, y } | ReplayInput::Move { x, y } | ReplayInput::Up { x, y } => {
                Some(Vec2::new(x, y).map_err(|_| "invalid replay cursor")?)
            }
            _ => None,
        };
        let moved = current.filter(|p| !self.points.contains(p) && Some(*p) != cursor);
        let mut current_hit = false;
        for (i, point) in self
            .points
            .iter()
            .copied()
            .chain(cursor)
            .chain(moved)
            .enumerate()
        {
            let hits = |index| {
                hit_test_view_narrow(
                    index,
                    &viewport,
                    point,
                    &NarrowPhaseOptions::default(),
                    &LayoutBoxesOnly,
                )
            };
            let (actual, expected) = (hits(&pipeline.index), hits(full));
            if actual.stats != expected.stats
                || actual.hits.len() != expected.hits.len()
                || actual
                    .hits
                    .iter()
                    .zip(&expected.hits)
                    .any(|(a, b)| (a.z, a.source, a.local_point) != (b.z, b.source, b.local_point))
            {
                return Err(format!(
                    "hit stack differs at ({}, {})",
                    point.x(),
                    point.y()
                ));
            }
            let top = match hit_test_canvas(
                &TransientLayer::new(),
                &pipeline.index,
                &viewport,
                point,
                &NarrowPhaseOptions::default(),
                &LayoutBoxesOnly,
            ) {
                CanvasHit::Node(node) => Some(node.z),
                CanvasHit::Empty => None,
                CanvasHit::Handle(_) => return Err("unexpected handle without a selection".into()),
            };
            if top != expected.hits.first().map(|hit| hit.z) {
                return Err("canvas click differs from the topmost hit".into());
            }
            let card_hit = actual.hits.iter().any(|hit| Some(hit.source) == self.card);
            if card_hit && pipeline.variant == Some(0) {
                return Err("hidden card remained selectable".into());
            }
            current_hit |= card_hit && Some(point) == current;
            if !pipeline.measuring {
                continue;
            }
            counts.queries += 1;
            if i == 0 && self.card.is_some() {
                if card_hit {
                    counts.card_hits += 1;
                } else {
                    counts.card_misses += 1;
                }
            }
        }
        if pipeline.measuring && current_hit {
            counts.current_hits += 1;
        }
        Ok(())
    }
}
