//! Prepare, update and release the bounded pair of canvas streams.

use super::super::abi;
use super::super::fixture::IMAGE_TEXTURE_FORMAT;
use super::super::lower::{
    clamp_sampler, finish, key, LowerError, PassRecord, Step, Stream, TexRef,
};
use super::super::window::Window;
use super::{
    content, coverage_vertices, record, Arc, Batch, CanvasCache, CanvasStats, CanvasUpdate,
    CanvasWorkers, Edits, FramePlan, FrameResources, ImageData, LoweredFrame, OpsTarget, PassClass,
    PreparedPan, Recorder, Transform2D, Translation, TranslationSource, Viewport,
};
use crate::backend::{
    BackendError, BlendState, DrawCommand, PipelineKey, RendererBackend, ShaderProgram, StencilMode,
};
use crate::clip_plan::exact_pan;
use crate::placeholder::TextureFilter;
use crate::render_graph::{ClearColor, ImportKind, LoadOp, PassKind, StoreOp, TextureFormat};

fn uniforms(offset: [f32; 2], [x, y]: [f32; 2], tint: Option<[f32; 4]>) -> Vec<u8> {
    abi::draw_uniforms(
        tint.unwrap_or([x, y, 0.0, 0.0]),
        abi::DEFAULT_DEPTH,
        if tint.is_some() {
            abi::MODE_CANVAS_STYLE
        } else {
            abi::MODE_PLAIN
        },
        offset,
    )
}

impl CanvasCache {
    /// The byte limit covers retained vertices, edits and image texels.
    pub fn new(target: OpsTarget, byte_limit: usize) -> Self {
        Self {
            target,
            byte_limit,
            stream: None,
            alternate: None,
            source: None,
        }
    }

    /// Allow one translated subtree to keep its geometry in the original
    /// pose. The source must satisfy the [TranslationSource] contract.
    pub fn with_translations(mut self, source: TranslationSource) -> Self {
        self.source = Some(source);
        self
    }

    /// The raster states a backend can prepare while a document opens.
    pub const fn pipeline_keys(format: TextureFormat) -> [PipelineKey; 3] {
        [
            key(
                ShaderProgram::CanvasCoverage,
                BlendState::Add,
                StencilMode::Disabled,
                TextureFormat::Rgba8Unorm,
            ),
            key(
                ShaderProgram::Canvas,
                BlendState::PremultipliedOver,
                StencilMode::Disabled,
                format,
            ),
            key(
                ShaderProgram::CanvasDevice,
                BlendState::PremultipliedOver,
                StencilMode::Disabled,
                format,
            ),
        ]
    }

    /// Prepare data and commands for the next frame. On an unsupported plan
    /// or insufficient cache space, return None for ordinary scene lowering.
    pub fn prepare<B: RendererBackend + ?Sized>(
        &mut self,
        backend: &mut B,
        plan: &FramePlan,
        viewport: &Viewport,
        resources: &dyn FrameResources,
        workers: Option<&dyn CanvasWorkers>,
    ) -> Result<Option<(CanvasStats, &LoweredFrame)>, LowerError> {
        let stats = match self.ensure_stream(backend, plan, viewport, resources, workers) {
            Ok(Some(stats)) => stats,
            Ok(None) => {
                self.clear(backend)?;
                return Ok(None);
            }
            Err(error) => {
                // A failed upload may already have changed part of a buffer.
                // Never let a later frame use it with the previous node list.
                let _ = self.clear(backend);
                return Err(error);
            }
        };
        let stream = self
            .stream
            .as_ref()
            .ok_or(LowerError::Graph("missing canvas stream"))?;
        Ok(Some((stats, &stream.frame)))
    }

    /// Release all resources on the backend that created this cache.
    pub fn clear<B: RendererBackend + ?Sized>(
        &mut self,
        backend: &mut B,
    ) -> Result<(), BackendError> {
        let current = self.stream.take().map_or(Ok(()), |s| s.release(backend));
        let alternate = self.alternate.take().map_or(Ok(()), |s| s.release(backend));
        current.and(alternate)
    }

    fn ensure_stream<B: RendererBackend + ?Sized>(
        &mut self,
        backend: &mut B,
        plan: &FramePlan,
        viewport: &Viewport,
        resources: &dyn FrameResources,
        workers: Option<&dyn CanvasWorkers>,
    ) -> Result<Option<CanvasStats>, LowerError> {
        // The last painter-ordered node only predicts which stream to try
        // first. Selection still validates every visible draw and asset.
        if self
            .alternate
            .as_ref()
            .is_some_and(|s| s.has_last_draw(plan))
            && !self.stream.as_ref().is_some_and(|s| s.has_last_draw(plan))
        {
            std::mem::swap(&mut self.stream, &mut self.alternate);
        }
        if let Some(stream) = &mut self.stream {
            if let Some(stats) = stream.update(backend, plan, viewport, resources)? {
                return Ok(Some(stats));
            }
        }
        if let Some(stream) = &mut self.alternate {
            if let Some(stats) = stream.update(backend, plan, viewport, resources)? {
                std::mem::swap(&mut self.stream, &mut self.alternate);
                return Ok(Some(stats));
            }
        }
        let target = &self.target;
        let mut byte_limit = self.byte_limit;
        let (world, offset) = if let Some(offset) = exact_pan(viewport) {
            let Ok(world) = Viewport::new(viewport.size(), Transform2D::identity()) else {
                return Ok(None);
            };
            (world, offset)
        } else {
            // Flatten curves in actual device space. Scaling an existing
            // tessellation would change both its tolerance and rasterization.
            let (a, b, c, d, _, _) = viewport.view().components();
            if a <= 0.0 || d <= 0.0 || b != 0.0 || c != 0.0 {
                return Ok(None);
            }
            (*viewport, [0.0; 2])
        };
        let translatable = world.view() == Transform2D::identity();
        if (!translatable && target.width.max(target.height) > u32::from(u16::MAX))
            || target.origin != [0, 0]
            || target.width == 0
            || target.height == 0
            || target.width as f32 != viewport.size().width()
            || target.height as f32 != viewport.size().height()
        {
            return Ok(None);
        }
        let recorder = Recorder::new(target.plan, target.width, target.height, target.space);
        let source = self.source.filter(|source| {
            viewport.view() == Transform2D::identity()
                && plan
                    .passes
                    .iter()
                    .flat_map(|p| p.draws.iter())
                    .any(|draw| source(draw.source.node()).is_some())
        });
        let build = |source, masks, entries| {
            record(
                &recorder,
                plan,
                &world,
                resources,
                byte_limit,
                workers,
                (source, masks, entries),
            )
        };
        let prior = self
            .stream
            .as_mut()
            .filter(|s| source.is_none() && s.viewport != world)
            .and_then(|s| {
                Some((
                    s.masks.next_zoom(plan.draw_effects.len())?,
                    std::mem::take(&mut s.entries),
                ))
            });
        let retry = prior.is_some() || source.is_some();
        let (masks, entries) =
            prior.unwrap_or_else(|| (super::Masks::new(source.is_some()), Vec::new()));
        let Some(Batch {
            translation,
            mut entries,
            image,
            chunks,
            masks,
        }) = build(source, masks, entries).or_else(|| {
            retry
                .then(|| build(None, super::Masks::default(), Vec::new()))
                .flatten()
        })
        else {
            return Ok(None);
        };
        let params = uniforms(offset, translation.offset(), None);
        let mut solids = Vec::with_capacity(chunks.len());
        let mut bands = Vec::with_capacity(chunks.len());
        for chunk in chunks.iter().rev() {
            let Some(streams) = chunk.streams() else {
                return Ok(None);
            };
            if !streams.solid.is_empty() {
                solids.push(streams.solid.as_slice());
            }
            if !streams.bands.is_empty() {
                bands.push(streams.bands.as_slice());
            }
        }
        if bands.is_empty() {
            return Ok(None);
        }
        let mut end = 0u32;
        let mut items = entries.iter_mut();
        for chunk in &chunks {
            let Some(streams) = chunk.streams() else {
                return Ok(None);
            };
            for count in &streams.counts {
                let Some(next) = end.checked_add(*count) else {
                    return Ok(None);
                };
                end = next;
                let Some(entry) = items.next() else {
                    return Ok(None);
                };
                entry.end = end;
            }
        }
        if items.next().is_some() {
            return Ok(None);
        }
        solids.reverse();
        bands.reverse();
        let solid_len = solids.iter().map(|part| part.len()).sum::<usize>();
        let band_len = bands.iter().map(|part| part.len()).sum::<usize>();
        let stats = CanvasStats {
            update: CanvasUpdate::Prepared,
            written_draws: entries.len(),
            vertex_bytes: solid_len + band_len,
        };
        let image_bytes = image.as_ref().map_or(0, |image| image.texels.len() * 4);
        // A large reversible edit can keep both vertex sets. Refill the
        // older buffers on subsequent changes. A zoom still gets the whole
        // budget and updates the same buffers in place.
        let half = byte_limit / 2;
        if stats.vertex_bytes + image_bytes <= half
            && self
                .stream
                .as_mut()
                .is_some_and(|s| s.viewport == world && s.limit(half))
        {
            byte_limit = half;
            std::mem::swap(&mut self.stream, &mut self.alternate);
        } else if let Some(stream) = self.alternate.take() {
            stream.release(backend)?;
        }
        if let Some(stream) = self.stream.as_mut().filter(|stream| {
            let compatible = match (&image, &stream.image) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            };
            compatible
                && (solid_len == 0) == (stream.capacity[0] == 0)
                && solid_len <= stream.capacity[0]
                && band_len <= stream.capacity[1]
        }) {
            if !stream.limit(byte_limit) {
                return Ok(None);
            }
            stream.edits.refill(
                backend,
                &mut stream.frame,
                &solids,
                &bands,
                end,
                if translatable {
                    ShaderProgram::Canvas
                } else {
                    ShaderProgram::CanvasDevice
                },
            )?;
            backend.update_buffer(stream.uniform, 0, &params)?;
            stream.source = translation.source;
            stream.masks = masks;
            stream.entries = entries;
            stream.viewport = world;
            return Ok(Some(CanvasStats {
                update: CanvasUpdate::Refilled,
                ..stats
            }));
        }
        let mut remaining = byte_limit
            .saturating_sub(stats.vertex_bytes)
            .saturating_sub(image_bytes);
        let mut capacity = [solid_len, band_len];
        if let Some(stream) = self.stream.take() {
            // Curves can cross a tessellation threshold while zooming. Retain
            // some room for the next change without doubling large buffers.
            for (next, previous) in capacity.iter_mut().zip(stream.capacity) {
                if *next != 0 {
                    let extra = if *next > previous {
                        *next / 8
                    } else {
                        (previous - *next).min(*next / 4)
                    };
                    let extra = extra.min(remaining);
                    *next += extra;
                    remaining -= extra;
                }
            }
            stream.release(backend)?;
        }
        let frame = lower_stream(
            backend,
            recorder,
            target,
            image.as_deref(),
            params,
            Upload {
                solids: &solids,
                bands: &bands,
                capacity,
                translatable,
            },
        )?;
        let uniform = frame
            .passes
            .iter()
            .flat_map(|p| &p.commands)
            .find_map(|cmd| match cmd {
                DrawCommand::SetUniforms {
                    buffer, offset: 0, ..
                } => Some(*buffer),
                _ => None,
            });
        let Some(uniform) = uniform else {
            frame.release(backend)?;
            return Err(LowerError::Graph("missing canvas uniform"));
        };
        let Some(edits) = Edits::new(&frame, remaining) else {
            frame.release(backend)?;
            return Err(LowerError::Graph("invalid canvas commands"));
        };
        self.stream = Some(PreparedPan {
            source: translation.source,
            capacity,
            edits,
            masks,
            output: target.plan,
            frame,
            uniform,
            entries,
            image,
            viewport: world,
        });
        Ok(Some(stats))
    }
}

impl PreparedPan {
    fn has_last_draw(&self, plan: &FramePlan) -> bool {
        let Some(last) = self.entries.last() else {
            return false;
        };
        plan.passes.iter().any(|pass| {
            let draw = match pass.class {
                PassClass::Opaque => pass.draws.first(),
                PassClass::Transparent => pass.draws.last(),
                _ => None,
            };
            draw.and_then(content)
                .is_some_and(|node| Arc::ptr_eq(node, &last.node))
        })
    }

    fn limit(&mut self, bytes: usize) -> bool {
        let image = self
            .image
            .as_ref()
            .map_or(0, |image| image.texels.len() * 4);
        bytes
            .checked_sub(self.capacity[0] + self.capacity[1] + image)
            .is_some_and(|remaining| self.edits.set_budget(remaining))
    }

    /// Returns None without uploading if a full encode is needed.
    fn update<B: RendererBackend + ?Sized>(
        &mut self,
        backend: &mut B,
        plan: &FramePlan,
        viewport: &Viewport,
        resources: &dyn FrameResources,
    ) -> Result<Option<CanvasStats>, BackendError> {
        let offset = if self.viewport.view() == viewport.view() {
            [0.0; 2]
        } else if self.viewport.view() == Transform2D::identity() {
            let Some(offset) = exact_pan(viewport) else {
                return Ok(None);
            };
            offset
        } else {
            return Ok(None);
        };
        let mut translation = Translation::new(self.source);
        if self.viewport.size() != viewport.size()
            || (self.source.is_some() && viewport.view() != Transform2D::identity())
            || self
                .select(plan, viewport, resources, &mut translation)
                .is_none()
        {
            return Ok(None);
        }
        let tint = self.edits.apply(backend, &mut self.frame)?;
        backend.update_buffer(
            self.uniform,
            0,
            &uniforms(offset, translation.offset(), tint),
        )?;
        Ok(Some(CanvasStats {
            update: CanvasUpdate::Reused,
            written_draws: self.edits.updated_draws(),
            vertex_bytes: self.edits.upload_size(),
        }))
    }

    fn release<B: RendererBackend + ?Sized>(self, backend: &mut B) -> Result<(), BackendError> {
        let result = self.edits.release(backend);
        result.and(self.frame.release(backend))
    }
}

struct Upload<'a> {
    solids: &'a [&'a [u8]],
    bands: &'a [&'a [u8]],
    capacity: [usize; 2],
    translatable: bool,
}

fn lower_stream<B: RendererBackend + ?Sized>(
    backend: &mut B,
    mut rec: Recorder,
    target: &OpsTarget,
    image: Option<&ImageData>,
    params: Vec<u8>,
    Upload {
        solids,
        bands,
        capacity,
        translatable,
    }: Upload<'_>,
) -> Result<LoweredFrame, LowerError> {
    let solid_len: usize = solids.iter().map(|part| part.len()).sum();
    let band_len: usize = bands.iter().map(|part| part.len()).sum();
    let window = Window::full(target.width, target.height);
    let (uniform_offset, uniform_size) = rec.uniform(params);
    let draw = |stream, count| Step::Draw {
        stream,
        first: 0,
        count,
        uniform_offset,
        uniform_size,
    };
    let [coverage_pipeline, movable, device] = CanvasCache::pipeline_keys(target.format);
    let canvas_pipeline = if translatable { movable } else { device };
    let mask_format = coverage_pipeline.color_format;
    let mask_texture = rec.builder.transient("clip ids", rec.desc(mask_format));
    let masks = rec.builder.pass("clip ids", PassKind::Raster);
    let coverage = rec.builder.color(
        masks,
        mask_texture,
        LoadOp::Clear,
        ClearColor::TRANSPARENT,
        StoreOp::Store,
    )?;
    let mut steps = Vec::new();
    if solid_len > 0 {
        steps.push(Step::Pipeline(coverage_pipeline));
        steps.push(draw(
            Stream::Solid,
            coverage_vertices(solid_len).ok_or(LowerError::Graph("too many mask vertices"))?,
        ));
    }
    rec.records.push(PassRecord {
        id: masks,
        format: mask_format,
        stencil: false,
        window,
        steps,
    });
    let surface = rec
        .builder
        .import("canvas", rec.desc(target.format), ImportKind::External);
    let main = rec.builder.pass("canvas", PassKind::Raster);
    rec.builder.read(main, coverage)?;
    let clear = target
        .clear
        .to_clear()
        .ok_or(LowerError::Graph("invalid canvas clear color"))?;
    let output = rec
        .builder
        .color(main, surface, LoadOp::Clear, clear, StoreOp::Store)?;
    rec.builder.set_output(output);
    let texture = match image {
        Some(data) => TexRef::Upload(rec.upload(
            data.width,
            data.height,
            IMAGE_TEXTURE_FORMAT,
            data.texture_bytes(&target.plan),
        )),
        None => TexRef::Graph(coverage),
    };
    rec.records.push(PassRecord {
        id: main,
        format: target.format,
        stencil: false,
        window,
        steps: vec![
            Step::Pipeline(canvas_pipeline),
            Step::Texture {
                slot: 0,
                texture,
                sampler: clamp_sampler(TextureFilter::Nearest),
            },
            Step::Texture {
                slot: 1,
                texture: TexRef::Graph(coverage),
                sampler: clamp_sampler(TextureFilter::Linear),
            },
            draw(
                Stream::Textured,
                u32::try_from(band_len / abi::canvas_stride(translatable) as usize)
                    .ok()
                    .and_then(|n| n.checked_mul(abi::BAND_VERTICES))
                    .ok_or(LowerError::Graph("too many canvas vertices"))?,
            ),
        ],
    });
    let graph = std::mem::take(&mut rec.builder).finish().compile()?;
    finish(
        backend,
        (target.width, target.height, target.format),
        &rec,
        graph,
        solids,
        bands,
        capacity,
    )
}
