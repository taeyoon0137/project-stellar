//! Reposition a subtree by projecting its child lists on demand. A second
//! move always starts at the original tree, avoiding chains of projections.

use super::{Arc, ClipStackRef, SceneNode, Transform2D, ZOrder};
use crate::bounds::Aabb;
use crate::stack::{ClipShape, Opacity, SceneBlendMode};

#[derive(Clone)]
pub(super) enum Motion {
    Disabled,
    /// All local and world positions, and all local render bounds, are on
    /// the exact grid below. The envelope may conservatively include old bounds.
    Ready(Aabb),
    /// Effect-free but includes a moving child. Do not stack projections.
    Container,
    /// The moved root owns the base subtree.
    Moved(Arc<SceneNode>),
    /// Projected geometry stays in its original coordinates for rendering.
    /// Ancestor clips up to the inherited depth stay in world space.
    Projected {
        base: Arc<SceneNode>,
        inherited: usize,
    },
}

impl Motion {
    pub(super) fn with_replacement(&self, child: &Motion) -> Motion {
        match (self, child) {
            (Motion::Ready(bounds), Motion::Ready(new)) => Motion::Ready(bounds.union(new)),
            (Motion::Disabled, _) | (_, Motion::Disabled) => Motion::Disabled,
            _ => Motion::Container,
        }
    }
}

// A binary32 significand holds 24 bits. With 6 fractional bits the sum
// world + (new root - old root) + local bound stays exact up to 4 * 2^16.
// All other transforms use the ordinary builder, including fractional
// translations that would round differently at different depths.
fn on_grid(value: f32) -> bool {
    value.abs() <= 65_536.0 && (value * 64.0).fract() == 0.0
}

fn offset(transform: Transform2D) -> Option<(f32, f32)> {
    let (a, b, c, d, x, y) = transform.components();
    ((a, b, c, d) == (1.0, 0.0, 0.0, 1.0) && on_grid(x) && on_grid(y)).then_some((x, y))
}

impl SceneNode {
    pub(crate) fn prepare_motion(&mut self, local: Transform2D) {
        let Some((x, y)) = offset(self.world_transform) else {
            return;
        };
        let paint = self.paint.get();
        if offset(local).is_none()
            || paint.opacity != Opacity::OPAQUE
            || paint.blend != SceneBlendMode::Normal
            || paint.layer_blur.get() > 0.0
        {
            return;
        }
        let bounds = self.local_render_bounds();
        if ![
            bounds.min_x(),
            bounds.min_y(),
            bounds.max_x(),
            bounds.max_y(),
        ]
        .into_iter()
        .all(on_grid)
        {
            return;
        }
        let mut envelope = bounds.translated(x, y);
        for child in self.children() {
            let Motion::Ready(child_bounds) = child.motion else {
                return;
            };
            envelope = envelope.union(&child_bounds);
        }
        self.motion = Motion::Ready(envelope);
    }

    /// Clip shapes translated with the group must use the same exact grid
    /// as the geometry. Other shapes are evaluated in their final position.
    pub(crate) fn exact_clip(shape: &ClipShape) -> bool {
        let ClipShape::Rect {
            rect, transform, ..
        } = shape
        else {
            return false;
        };
        let bounds = Aabb::from_rect(*rect);
        offset(*transform).is_some()
            && [
                bounds.min_x(),
                bounds.min_y(),
                bounds.max_x(),
                bounds.max_y(),
            ]
            .into_iter()
            .all(on_grid)
    }

    pub(crate) fn exact_leaf_bounds(&self) -> Option<Aabb> {
        match self.motion {
            Motion::Ready(bounds) if self.child_count() == 0 => Some(bounds),
            _ => None,
        }
    }

    /// True when the builder has ruled out compositing effects at every
    /// level. An empty visible range then needs no layer or draw commands.
    pub fn known_effect_free(&self) -> bool {
        !matches!(self.motion, Motion::Disabled)
    }

    /// A projected branch may be drawn by first finding the visible z ranges.
    /// Its child positions are evaluated on access and it has no layer effects.
    pub fn has_projected_children(&self) -> bool {
        self.child_count() > 0 && matches!(self.motion, Motion::Moved(_) | Motion::Projected { .. })
    }

    /// Direct child whose subtree spans this z. Search the original list
    /// before projecting, so a hit only materializes chunks along its path.
    pub fn child_covering(&self, z: ZOrder) -> Option<&Arc<SceneNode>> {
        self.child(self.slot_covering(z)?)
    }

    pub(crate) fn slot_covering(&self, z: ZOrder) -> Option<usize> {
        let base = match &self.motion {
            Motion::Moved(base) => base,
            _ => self,
        };
        if z <= base.z() || z > base.last_z() {
            return None;
        }
        let rank = z.0 - base.z().0 - 1;
        let count = base.child_count();
        // A dense list of leaves maps directly to child slots. With
        // repeated components try the first subtree's stride, then check
        // the actual range. Ragged and sparse siblings still use the tree.
        if base.last_z().0 - base.z().0 == count as u64 {
            return Some(rank as usize);
        }
        let (mut low, mut high) = (0, count);
        if count > crate::persistent::WIDTH {
            let stride = base.child(0)?.last_z().0 - base.z().0;
            let slot = (rank / stride).min(count as u64 - 1) as usize;
            let node = base.child(slot)?;
            if node.last_z() < z {
                low = slot + 1;
            } else if node.z() > z {
                high = slot;
            } else {
                return Some(slot);
            }
        }
        while low < high {
            let mid = low + (high - low) / 2;
            if base.child(mid)?.last_z() < z {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        if base.child(low)?.z() > z {
            return None;
        }
        Some(low)
    }

    pub(crate) fn translated(self: &Arc<Self>, world: Transform2D) -> Option<Arc<Self>> {
        let base = match &self.motion {
            Motion::Ready(_) => self,
            Motion::Moved(base) => base,
            Motion::Disabled | Motion::Projected { .. } | Motion::Container => return None,
        };
        let (x, y) = offset(world)?;
        let (_, _, _, _, old_x, old_y) = base.world_transform.components();
        if world == base.world_transform {
            return Some(Arc::clone(base));
        }
        let mut next = base.project(x - old_x, y - old_y, &base.clip, base.clip.depth());
        next.motion = Motion::Moved(Arc::clone(base));
        Some(Arc::new(next))
    }

    pub(crate) fn translation(&self) -> Option<(&Arc<Self>, Aabb, f32, f32)> {
        let Motion::Moved(base) = &self.motion else {
            return None;
        };
        let Motion::Ready(bounds) = base.motion else {
            return None;
        };
        let (_, _, _, _, x, y) = self.world_transform.components();
        let (_, _, _, _, old_x, old_y) = base.world_transform.components();
        Some((base, bounds, x - old_x, y - old_y))
    }

    /// Original geometry and the number of fixed ancestor clips when a
    /// whole subtree has been translated without changing its content.
    pub fn translation_source(&self) -> Option<(&Arc<SceneNode>, usize)> {
        match &self.motion {
            Motion::Moved(base) => Some((base, base.clip.depth())),
            Motion::Projected { base, inherited } => Some((base, *inherited)),
            _ => None,
        }
    }

    fn project(self: &Arc<Self>, dx: f32, dy: f32, clip: &ClipStackRef, fixed: usize) -> Self {
        let (_, _, _, _, x, y) = self.world_transform.components();
        let world_transform =
            Transform2D::new(1.0, 0.0, 0.0, 1.0, x + dx, y + dy).expect("checked binary grid");
        let children = if let Some(child) = self.child(0) {
            // Frame clips are applied to children, never to the frame itself.
            // Prefix clips from outside the moved subtree stay in world space.
            let mut inherited = clip.clone();
            if child.clip.depth() > self.clip.depth() {
                if let Some(mut shape) = child.clip.innermost().cloned() {
                    match &mut shape {
                        ClipShape::Rect { transform, .. } | ClipShape::Path { transform, .. } => {
                            *transform = world_transform
                        }
                    }
                    inherited = clip.push(shape);
                }
            }
            let place = move |child: &Arc<Self>| Arc::new(child.project(dx, dy, &inherited, fixed));
            // A single leaf chunk will be projected as a unit on first
            // access. Avoid two deferred allocations when all children
            // are leaves. This cannot recurse past one additional level.
            if self.child_count() <= crate::persistent::WIDTH
                && self.subtree_len() == self.child_count() as u64 + 1
            {
                self.children().map(place).collect()
            } else {
                self.children.projected(place)
            }
        } else {
            Default::default()
        };
        SceneNode {
            source: self.source,
            content: self.content.clone(),
            world_transform,
            layout_rect: self.layout_rect,
            clip: clip.clone(),
            paint: self.paint.clone(),
            z: self.z,
            hit: self.hit,
            children,
            motion: Motion::Projected {
                base: Arc::clone(self),
                inherited: fixed,
            },
            subtree_len: self.subtree_len,
            last_z: self.last_z,
        }
    }
}
