//! Build clip coverage and compact trapezoids for worker and edit streams.

use std::collections::HashMap;
use stellar_scene::geometry::{FillRule, PathCommand};
use stellar_scene::spatial::{GridIndex, SpatialIndex};
use stellar_scene::stack::{ClipStackRef, PaintLayer};
use stellar_scene::visibility::clip_shape_world_bounds;

use super::super::abi;
use super::super::fill::Sweep;
use super::super::scene::rounded_rect_commands;
use super::super::scene::ImageQuad;
use super::{
    Aabb, ClipShape, Encoder, FrameResources, ImageData, OutputColorPlan, Primitive, SceneContent,
    SceneNode, Streams, Transform2D,
};
use crate::color::to_working;
use crate::output_color::OutputColor;
use crate::placeholder::TextureFilter;
use crate::tessellation::FillStyle;

struct Slot {
    id: u32,
    // Retain the allocation used as the identity key even while it is
    // outside the viewport. The mesh itself is regenerated at each scale.
    _stack: ClipStackRef,
    frame: u32,
}

#[derive(Default)]
pub(super) struct Masks {
    split: bool,
    first_id: usize,
    ids: HashMap<usize, Slot>,
    frame: u32,
    areas: GridIndex<u32>,
    hits: Vec<u32>,
}

#[derive(Clone, Copy)]
pub(super) struct Clip {
    rect: [f32; 4],
    mask: u32,
    rounded: bool,
    moving: bool,
}

impl Masks {
    pub(super) fn new(split: bool) -> Self {
        Self {
            split,
            ..Self::default()
        }
    }

    /// For a stationary scene, disjoint world clips remain disjoint under
    /// a common scale. Keep a bounded reservation across zoom changes.
    pub(super) fn next_zoom(&mut self, draws: usize) -> Option<Self> {
        if self.split || self.ids.is_empty() || self.ids.len() > draws.saturating_mul(2).min(16_384)
        {
            return None;
        }
        self.frame = self.frame.checked_add(1)?;
        Some(std::mem::take(self))
    }

    pub(super) fn overlay(&self) -> Self {
        Self {
            split: self.split,
            first_id: self.ids.len(),
            ..Self::default()
        }
    }

    pub(super) fn clip(
        &mut self,
        node: &SceneNode,
        viewport: &super::Viewport,
        fixed: Option<usize>,
        base: Option<&Self>,
    ) -> Option<(Clip, Option<usize>)> {
        let view = viewport.view();
        let mut mask = None;
        let mut clip = Clip {
            rect: [-f32::MAX, -f32::MAX, f32::MAX, f32::MAX],
            mask: 0,
            rounded: !node.clip().is_empty(),
            moving: fixed.is_some(),
        };
        let mut stack = node.clip();
        while let Some(shape) = stack.innermost() {
            let stationary = stack.depth() <= fixed.unwrap_or_default();
            if let ClipShape::Rect {
                rect,
                radii,
                transform,
            } = shape
            {
                let (_, b, c, _, _, _) = transform.components();
                if b == 0.0 && c == 0.0 && radii.components() == (0.0, 0.0, 0.0, 0.0) {
                    let device = transform.then(&view).ok()?;
                    let bounds = Aabb::from_rect(*rect).transformed(&device)?;
                    if stationary {
                        let viewport = viewport.world_bounds();
                        if bounds.intersection(&viewport) != Some(viewport) {
                            return None;
                        }
                        stack = stack.outer()?;
                        continue;
                    }
                    let rect = &mut clip.rect;
                    rect[0] = rect[0].max(bounds.min_x());
                    rect[1] = rect[1].max(bounds.min_y());
                    rect[2] = rect[2].min(bounds.max_x());
                    rect[3] = rect[3].min(bounds.max_y());
                    stack = stack.outer()?;
                    continue;
                }
            }
            // One non-rectangular clip per draw. Shared parent clips
            // reference the same immutable stack entry and share a mesh.
            if stationary || clip.mask != 0 {
                return None;
            }
            let key = stack.storage_addr();
            let id = if let Some(slot) = self.ids.get_mut(&key) {
                if slot.frame != self.frame {
                    mask = Some(node.clip().depth() - stack.depth());
                    slot.frame = self.frame;
                }
                slot.id
            } else if let Some((base, slot)) = base.and_then(|b| Some((b, b.ids.get(&key)?))) {
                // A reservation alone does not imply there are mask vertices
                // for this frame. The caller can still record a fresh stream.
                if slot.frame != base.frame {
                    return None;
                }
                slot.id
            } else {
                let bounds = clip_shape_world_bounds(shape)?;
                let id = self.first_id.checked_add(self.ids.len())?.checked_add(1)?;
                // Each RGBA8 pair holds one 16-bit ID. Overlapping clips
                // write different pairs, so additive blending preserves both.
                // Reserve the base stream's pairs even for hidden ranges.
                let id = u32::from(u16::try_from(id).ok()?);
                self.hits.clear();
                self.areas.query_rect(&bounds, &mut self.hits);
                if let Some(base) = base {
                    base.areas.query_rect(&bounds, &mut self.hits);
                }
                let used = self
                    .hits
                    .iter()
                    .fold(0u32, |mask, id| mask | (1 << (id >> 16)));
                // Two independently moving sets must keep separate lanes even
                // if their rectangles happen not to overlap in this frame.
                let lane = if self.split {
                    u32::from(clip.moving)
                } else {
                    (!used).trailing_zeros()
                };
                if lane >= 2 || used & (1 << lane) != 0 {
                    return None;
                }
                let id = id | (lane << 16);
                self.areas.insert(id, bounds).ok()?;
                mask = Some(node.clip().depth() - stack.depth());
                self.ids.insert(
                    key,
                    Slot {
                        id,
                        _stack: stack.clone(),
                        frame: self.frame,
                    },
                );
                id
            };
            if self.split && id >> 16 != u32::from(clip.moving) {
                return None;
            }
            clip.mask = id;
            stack = stack.outer()?;
        }
        Some((clip, mask))
    }
}

pub(super) fn image_sample(
    resources: &dyn FrameResources,
    current: &SceneNode,
    geometry: &SceneNode,
) -> Option<std::sync::Arc<ImageData>> {
    let SceneContent::Image(image) = current.content() else {
        return None;
    };
    if !current.paint().get().layers.is_empty()
        || (!std::ptr::eq(current, geometry) && current.content() != geometry.content())
    {
        return None;
    }
    let data = resources.image(current, image).ok()??;
    data.validate_size().ok()?;
    Some(data)
}

// A single-sample attachment samples half-integer pixel centers. A band
// wholly inside the gap around an integer cannot reach one. Leave 1/16
// pixel at either end for rasterization and vertex rounding. Translatable
// geometry must retain every band, even between the current sample rows.
fn contains_sample(low: f64, high: f64) -> bool {
    let gap = low.round();
    gap.abs() > 32_768.0 || low <= gap - 0.4375 || high >= gap + 0.4375
}

// Use the same two triangles as the ordinary fill mesh, without allocating
// a vertex vector, an index vector and an expanded mesh for every clip.
fn bands(
    sweep: &mut Sweep,
    path: &[PathCommand],
    transform: &Transform2D,
    rule: FillRule,
    fixed: bool,
    mut push: impl FnMut([f64; 6]) -> bool,
) -> Option<()> {
    sweep
        .flatten(
            path,
            f64::from(FillStyle::default().tolerance.get()),
            Some(transform),
        )
        .ok()?;
    sweep
        .bands(
            rule,
            |a, b| !fixed || contains_sample(a, b),
            |[(l0, y0), (r0, _), (r1, y1), (l1, _)]| {
                if (l0 < r0 || l1 < r1)
                    && (!fixed || contains_sample(l0.min(l1), r0.max(r1)))
                    && !push([l0, r0.max(l0), r1, l1.min(r1), y0, y1])
                {
                    return Err(crate::tessellation::TessellationError::Failed {
                        reason: "canvas vertex budget exceeded",
                    });
                }
                Ok(())
            },
        )
        .ok()
}

pub(super) fn coverage_vertices(bytes: usize) -> Option<u32> {
    u32::try_from(bytes / abi::COVERAGE_BAND_STRIDE as usize)
        .ok()?
        .checked_mul(abi::BAND_VERTICES)
}

#[derive(Default)]
pub(super) struct Scratch {
    sweep: Sweep,
    commands: Vec<PathCommand>,
}

impl Primitive {
    pub(super) fn append(
        &self,
        out: &mut Streams,
        scratch: &mut Scratch,
        plan: &OutputColorPlan,
        available: &mut usize,
        view: Transform2D,
    ) -> Option<()> {
        if view == Transform2D::identity() {
            self.record::<true>(out, scratch, plan, available, view)
        } else {
            self.record::<false>(out, scratch, plan, available, view)
        }
    }

    fn record<const PAN: bool>(
        &self,
        out: &mut Streams,
        scratch: &mut Scratch,
        plan: &OutputColorPlan,
        available: &mut usize,
        view: Transform2D,
    ) -> Option<()> {
        let Scratch { sweep, commands } = scratch;
        let node = &self.node;
        let clip = self.clip;
        let mask = clip.mask | (u32::from(clip.moving) << 17);
        if let Some(index) = self.mask {
            let shape = node.clip().iter_inner_first().nth(index)?;
            let (path, rule, transform) = Encoder::clip_commands(shape, commands)?;
            let device = transform.then(&view).ok()?;
            let start = out.solid.len();
            let remaining = *available;
            let stride = abi::COVERAGE_BAND_STRIDE as usize;
            bands(sweep, path, &device, rule, !PAN, |coords| {
                if out.solid.len() - start + stride > remaining {
                    return false;
                }
                let [a, b, c, d, e, f] = coords.map(|x| (x as f32).to_bits());
                out.solid.extend_from_slice(
                    [a, b, c, d, e, f, mask]
                        .map(u32::to_le_bytes)
                        .as_flattened(),
                );
                true
            })?;
            *available = remaining.checked_sub(out.solid.len() - start)?;
        }

        let start = out.bands.len();
        let remaining = *available;
        let stride = abi::canvas_stride(PAN) as usize;
        if remaining < stride * 2 {
            return None;
        }
        let material = |bytes: &mut Vec<u8>, tint: [f32; 4], kind: u32| {
            let flags = kind | if clip.rounded { 4 } else { 0 };
            let mark = u32::from(abi::STYLE_ORIGINAL) << 24;
            bytes.extend_from_slice(tint.map(f32::to_le_bytes).as_flattened());
            if PAN {
                bytes.extend_from_slice(clip.rect.map(f32::to_le_bytes).as_flattened());
                bytes.extend_from_slice(&(mask | (flags << 24)).to_le_bytes());
                bytes.extend_from_slice(&mark.to_le_bytes());
            } else {
                // At a single sample per pixel, x + 0.5 >= edge iff
                // x >= ceil(edge - 0.5). Device targets fit in u16 and
                // the saturating cast clamps clips outside the target.
                let rect = clip.rect.map(|v| (f64::from(v) - 0.5).ceil() as u16);
                bytes.extend_from_slice(rect.map(u16::to_le_bytes).as_flattened());
                bytes.extend_from_slice(&(mask | (flags << 18) | mark).to_le_bytes());
            }
        };
        if let Some(size) = self.image_size {
            let SceneContent::Image(image) = node.content() else {
                return None;
            };
            let device = node.world_transform().then(&view).ok()?;
            let op = ImageQuad::place(node, image, &device, size).ok()??;
            let kind = match op.filter {
                TextureFilter::Nearest => 1,
                TextureFilter::Linear => 2,
            };
            // In a fixed view two UVs fit in the otherwise repeated opacity.
            let tint = if PAN {
                [1.0; 4]
            } else {
                [1.0, 0.0, op.uv[2], op.uv[3]]
            };
            material(&mut out.bands, tint, kind);
            out.bands
                .extend_from_slice(op.rect.map(f32::to_le_bytes).as_flattened());
            if PAN {
                out.bands
                    .extend_from_slice(op.uv.map(f32::to_le_bytes).as_flattened());
                out.bands.extend_from_slice(&0u32.to_le_bytes());
            } else {
                out.bands
                    .extend_from_slice([op.uv[0], op.uv[1]].map(f32::to_le_bytes).as_flattened());
            }
            out.bands.extend_from_slice(&1u32.to_le_bytes());
        } else {
            let [PaintLayer::Fill(paint)] = node.paint().get().layers.as_slice() else {
                return None;
            };
            let tint = to_working(plan, OutputColor::from_paint(*paint)).rgba;
            let (geometry, rule) = match node.content() {
                SceneContent::Rect(rect) => (
                    rounded_rect_commands(rect.rect, rect.radii.components(), commands)?,
                    FillRule::NonZero,
                ),
                SceneContent::Path(path) => (path.geometry.commands(), path.fill_rule),
                _ => return None,
            };
            let device = node.world_transform().then(&view).ok()?;
            material(&mut out.bands, tint, 0);
            bands(sweep, geometry, &device, rule, !PAN, |coords| {
                let written = out.bands.len() - start;
                if written + stride > remaining {
                    return false;
                }
                let distance = (written / stride) as u32;
                if PAN {
                    // Separate exact whole pixels from fractional residuals
                    // before translating.
                    let mut whole = [0i16; 6];
                    let mut fraction = [0f32; 6];
                    for i in 0..6 {
                        let rounded = coords[i].round();
                        if rounded.abs() > 32767.0 {
                            return false;
                        }
                        whole[i] = rounded as i16;
                        fraction[i] = (coords[i] - rounded) as f32;
                    }
                    out.bands
                        .extend_from_slice(fraction.map(f32::to_le_bytes).as_flattened());
                    out.bands
                        .extend_from_slice(whole.map(i16::to_le_bytes).as_flattened());
                    out.bands.extend_from_slice(&distance.to_le_bytes());
                } else {
                    let [a, b, c, d, y0, y1] = coords.map(|v| v as f32);
                    if y0 == y1 {
                        return true;
                    }
                    let words = [
                        a.to_bits(),
                        b.to_bits(),
                        c.to_bits(),
                        d.to_bits(),
                        y0.to_bits(),
                        y1.to_bits(),
                        distance,
                    ];
                    out.bands
                        .extend_from_slice(words.map(u32::to_le_bytes).as_flattened());
                }
                true
            })?;
            if out.bands.len() == start + stride {
                out.bands.truncate(start);
            }
        }
        let bytes = out.bands.len() - start;
        let bands = u32::try_from(bytes / stride).ok()?;
        out.counts.push(bands.checked_mul(abi::BAND_VERTICES)?);
        *available = remaining.checked_sub(bytes)?;
        Some(())
    }
}
