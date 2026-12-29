//! A painter-ordered stream for axis-aligned viewports. A change in zoom
//! rebuilds geometry at the new device tolerance. Exact pans only move it.
//!
//! The source nodes stay alive with the stream. Only reuse it when every
//! visible draw still refers to the same immutable node and image. Two
//! independent clip IDs can coexist at a pixel. Unsupported overlaps,
//! effects and asset combinations go through ordinary scene lowering.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use stellar_scene::bounds::Aabb;
use stellar_scene::node::{SceneContent, SceneNode};
use stellar_scene::stack::{ClipShape, ClipStackRef, SceneBlendMode};
use stellar_scene::visibility::{clip_world_bounds, ClipBounds, Viewport};
use stellar_scene::Transform2D;

use super::fixture::ImageData;
use super::lower::{LoweredFrame, OpsTarget, Recorder};
use super::scene::{Encoder, FrameResources};
use crate::backend::BufferHandle;
use crate::clip_plan::ClipPlan;
use crate::output_color::OutputColorPlan;
use crate::pass_compiler::{DrawSource, FramePlan, PassClass, PlannedDraw};

mod cache;
mod edits;
mod exposure;
mod geometry;
mod styles;
mod translation;
use translation::Translation;

/// Immutable geometry of a translated scene node and the number of fixed
/// ancestor clips. Only supply this relation for a pure translation of an
/// unchanged subtree, including all local paints, image inputs and clips.
pub type TranslationSource = fn(&SceneNode) -> Option<(&Arc<SceneNode>, usize)>;
use edits::Edits;
use geometry::{coverage_vertices, image_sample, Clip, Masks};

struct Entry {
    z: stellar_scene::ZOrder,
    fixed: Option<usize>,
    node: Arc<SceneNode>,
    bounds: Aabb,
    end: u32,
}

impl Entry {
    fn matches(&self, node: &Arc<SceneNode>) -> bool {
        Arc::ptr_eq(&self.node, node)
            || (self.same_geometry(node) && self.node.paint() == node.paint())
    }

    fn same_geometry(&self, node: &SceneNode) -> bool {
        self.node.source() == node.source()
            && self.node.world_transform() == node.world_transform()
            && self.node.content() == node.content()
            && self.node.clip() == node.clip()
    }

    // A node touching only the viewport edge covers no target samples.
    fn overlaps(&self, view: &Aabb) -> bool {
        self.bounds.min_x() < view.max_x()
            && self.bounds.min_y() < view.max_y()
            && self.bounds.max_x() > view.min_x()
            && self.bounds.max_y() > view.min_y()
    }
}

/// A single target with bounded vertex and image memory. Wait for the previous
/// submission before preparing a frame or clearing the cache. Use one cache
/// per in-flight slot and clear it on memory pressure or target replacement.
pub struct CanvasCache {
    target: OpsTarget,
    byte_limit: usize,
    stream: Option<PreparedPan>,
    alternate: Option<PreparedPan>,
    source: Option<TranslationSource>,
}

/// Work performed to supply a canvas frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasUpdate {
    /// New target, textures and vertex buffers.
    Prepared,
    /// New geometry in existing buffers, e.g. after a zoom.
    Refilled,
    /// The original geometry, optionally with small edits.
    Reused,
}

/// Vertex transfer counts exclude the view uniform and any image upload.
#[derive(Clone, Copy, Debug)]
pub struct CanvasStats {
    /// Which resources were reused.
    pub update: CanvasUpdate,
    /// Number of primitives written this frame.
    pub written_draws: usize,
    /// Number of vertex bytes transferred, including clip coverage.
    pub vertex_bytes: usize,
}

struct PreparedPan {
    source: Option<TranslationSource>,
    capacity: [usize; 2],
    frame: LoweredFrame,
    uniform: BufferHandle,
    entries: Vec<Entry>,
    image: Option<Arc<ImageData>>,
    viewport: Viewport,
    edits: Edits,
    masks: Masks,
    output: OutputColorPlan,
}

// Main opaque draws are front-to-back, transparent draws back-to-front.
// Merge by depth without allocating or sorting another copy of the plan.
fn ordered(plan: &FramePlan) -> Option<impl Iterator<Item = &PlannedDraw>> {
    if !plan.layers.is_empty()
        || !plan.effect_passes.is_empty()
        || plan.draw_effects.iter().any(|effect| {
            effect.node_opacity.get() != 1.0
                || effect.composite.mode != SceneBlendMode::Normal
                || !effect.shadows.is_empty()
        })
    {
        return None;
    }
    let mut opaque = None;
    let mut transparent = None;
    for pass in &plan.passes {
        let slot = match pass.class {
            PassClass::Opaque => &mut opaque,
            PassClass::Transparent => &mut transparent,
            _ => return None,
        };
        if slot.replace(pass.draws.as_slice()).is_some() {
            return None;
        }
    }
    let mut front = opaque.unwrap_or_default().iter().rev().peekable();
    let mut back = transparent.unwrap_or_default().iter().peekable();
    Some(std::iter::from_fn(move || {
        match (front.peek(), back.peek()) {
            (Some(x), Some(y)) if x.depth < y.depth => front.next(),
            (_, Some(_)) => back.next(),
            _ => front.next(),
        }
    }))
}

fn content(draw: &PlannedDraw) -> Option<&Arc<SceneNode>> {
    if draw.blend != SceneBlendMode::Normal
        || draw.opacity.get() != 1.0
        || draw.clip == ClipPlan::Culled
    {
        return None;
    }
    match &draw.source {
        DrawSource::Content(node) => Some(node),
        _ => None,
    }
}

/// An optional scheduler for independent tessellation jobs. Each job
/// belongs to this one immutable frame. The render thread can finish any
/// chunk itself if the queue is full, stopped, or running on one worker.
pub trait CanvasWorkers {
    /// Offer work without blocking. It is safe to reject a job by dropping it.
    fn schedule(&self, job: Box<dyn FnOnce() + Send>);
}

struct Primitive {
    node: Arc<SceneNode>,
    clip: Clip,
    // Find the immutable mask by depth. Workers only need the texture
    // dimensions, so they do not compete to release a shared image.
    mask: Option<usize>,
    image_size: Option<[u32; 2]>,
}

#[derive(Default)]
struct Streams {
    solid: Vec<u8>,
    bands: Vec<u8>,
    counts: Vec<u32>,
}

struct Chunk {
    items: std::sync::Mutex<Vec<Primitive>>,
    view: Transform2D,
    plan: OutputColorPlan,
    available: Arc<AtomicUsize>,
    result: OnceLock<Option<Streams>>,
}

// A few hundred primitives amortize a queue operation while keeping the
// last long path from monopolizing the entire frame.
const CHUNK_SIZE: usize = 128;

fn reserve_bytes(available: &AtomicUsize, bytes: usize) -> Option<()> {
    if bytes == 0 {
        return Some(());
    }
    available
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
            left.checked_sub(bytes)
        })
        .ok()?;
    Some(())
}

impl Chunk {
    fn streams(&self) -> Option<&Streams> {
        self.result
            .get_or_init(|| {
                let mut scratch = geometry::Scratch::default();
                // Charge the shared limit in batches. Workers can build at
                // most 16 KiB plus one primitive each before synchronizing.
                let mut limit = self.available.load(Ordering::Relaxed);
                let mut remaining = limit;
                // Finish with the input references on the producing worker.
                // The OnceLock gives exactly one reader ownership of this batch.
                let mut items = self.items.lock().ok()?;
                // Reserve a short run of bands per primitive. This is an
                // allocation hint only. The shared byte limit still covers
                // both clip coverage and content.
                let stride = super::abi::canvas_stride(self.view == Transform2D::identity());
                let mut streams = Streams {
                    bands: Vec::with_capacity((items.len() * 8 * stride as usize).min(limit)),
                    counts: Vec::with_capacity(items.len()),
                    ..Streams::default()
                };
                for primitive in &*items {
                    primitive.append(
                        &mut streams,
                        &mut scratch,
                        &self.plan,
                        &mut remaining,
                        self.view,
                    )?;
                    if limit - remaining >= 16 * 1024 {
                        reserve_bytes(&self.available, limit - remaining)?;
                        limit = self.available.load(Ordering::Relaxed);
                        remaining = limit;
                    }
                }
                reserve_bytes(&self.available, limit - remaining)?;
                items.clear();
                Some(streams)
            })
            .as_ref()
    }
}

struct Batch {
    translation: Translation,
    entries: Vec<Entry>,
    image: Option<Arc<ImageData>>,
    chunks: Vec<Arc<Chunk>>,
    masks: Masks,
}

fn record(
    rec: &Recorder,
    plan: &FramePlan,
    viewport: &Viewport,
    resources: &dyn FrameResources,
    byte_limit: usize,
    workers: Option<&dyn CanvasWorkers>,
    (source, mut masks, previous): (Option<TranslationSource>, Masks, Vec<Entry>),
) -> Option<Batch> {
    let mut entries = Vec::with_capacity(plan.draw_effects.len());
    let mut prior = previous.into_iter().peekable();
    let mut translation = Translation::new(source);
    let mut image = None;
    let available = Arc::new(AtomicUsize::new(byte_limit));
    let mut chunks = Vec::with_capacity(plan.draw_effects.len().div_ceil(CHUNK_SIZE));
    let mut items = Vec::with_capacity(CHUNK_SIZE);
    let mut enqueue = |items| {
        let chunk = Arc::new(Chunk {
            items: std::sync::Mutex::new(items),
            view: viewport.view(),
            plan: rec.plan,
            available: Arc::clone(&available),
            result: OnceLock::new(),
        });
        if let Some(workers) = workers.filter(|_| plan.draw_effects.len() > CHUNK_SIZE) {
            let job = Arc::downgrade(&chunk);
            workers.schedule(Box::new(move || {
                if let Some(chunk) = job.upgrade() {
                    let _ = chunk.streams();
                }
            }));
        }
        chunks.push(chunk);
    };
    // A device-space stream can only be selected again at this exact
    // viewport. Treat every skipped draw as potentially visible. A stream
    // shared across pans needs the actual clipped bounds instead.
    let device_region =
        (viewport.view() != Transform2D::identity()).then(|| viewport.world_bounds());
    let mut last_clip: Option<(&ClipStackRef, Option<usize>, Clip)> = None;
    for draw in ordered(plan)? {
        let current = content(draw)?;
        let (node, fixed) = translation.resolve(current)?;
        let bounds = if let Some(region) = device_region {
            region
        } else if fixed.is_some() {
            node.world_render_bounds()?
        } else {
            let bounds = node.world_render_bounds()?;
            match clip_world_bounds(node.clip()) {
                ClipBounds::Unclipped => bounds,
                ClipBounds::Bounded(clip) => bounds.intersection(&clip)?,
                ClipBounds::Empty => return None,
            }
        };
        let (clip, mask) = match last_clip {
            Some((stack, depth, clip)) if depth == fixed && stack.ptr_eq(node.clip()) => {
                (clip, None)
            }
            _ => {
                let pair = masks.clip(node, viewport, fixed, None)?;
                last_clip = Some((node.clip(), fixed, pair.0));
                pair
            }
        };
        let sample = match node.content() {
            SceneContent::Image(_) => {
                let data = image_sample(resources, current, node)?;
                let size = [data.width, data.height];
                if let Some(known) = &image {
                    if !Arc::ptr_eq(known, &data) {
                        return None;
                    }
                } else {
                    reserve_bytes(&available, data.texels.len().checked_mul(4)?)?;
                    image = Some(data);
                }
                Some(size)
            }
            SceneContent::Path(_) | SceneContent::Rect(_) => None,
            _ => return None,
        };
        // Reuse the existing strong reference while zooming. Draw order
        // and the *current* immutable node still determine every entry.
        let z = node.z();
        while prior.next_if(|old| old.z < z).is_some() {}
        let retained = prior
            .next_if(|old| Arc::ptr_eq(&old.node, node))
            .map_or_else(|| Arc::clone(node), |old| old.node);
        entries.push(Entry {
            z,
            fixed,
            node: retained,
            bounds,
            end: 0,
        });
        items.push(Primitive {
            node: Arc::clone(node),
            clip,
            mask,
            image_size: sample,
        });
        if items.len() == CHUNK_SIZE {
            enqueue(std::mem::replace(
                &mut items,
                Vec::with_capacity(CHUNK_SIZE),
            ));
        }
    }
    if !items.is_empty() {
        enqueue(items);
    }
    Some(Batch {
        translation,
        entries,
        image,
        chunks,
        masks,
    })
}
