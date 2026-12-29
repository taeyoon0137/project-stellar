//! Keep unchanged ranges in the immutable canvas buffer. Splice small
//! replacement ranges in painter order. Overlay clip IDs must leave the
//! base coverage intact, including clips used by neighbors.

use std::sync::Arc;

use stellar_scene::node::SceneContent;
use stellar_scene::visibility::Viewport;

use super::exposure::Exposure;
use super::{
    content, coverage_vertices, image_sample, ordered, FramePlan, FrameResources, LoweredFrame,
    PreparedPan, Primitive, Streams,
};
use crate::backend::{
    BackendError, BackendErrorKind, BufferDesc, BufferHandle, BufferUsage, DrawCommand,
    RendererBackend, ShaderProgram,
};

// Beyond this many new draws, rebuild the frame in parallel.
const MAX_SERIAL_EDITS: usize = 256;

struct Run {
    edited: bool,
    first: u32,
    end: u32,
}

#[derive(Default)]
struct Uploaded {
    solid: usize,
    bands: usize,
    draws: usize,
}

pub(super) struct Edits {
    original: BufferHandle,
    coverage: Option<BufferHandle>,
    commands: usize,
    mask_commands: usize,
    budget: usize,
    buffer: Option<(BufferHandle, usize)>,
    data: Streams,
    runs: Vec<Run>,
    styles: super::styles::Styles,
    exposure: Option<Exposure>,
    uploaded: Uploaded,
    bytes_written: usize,
    draws_written: usize,
}

fn draw(first: u32, count: u32) -> DrawCommand {
    DrawCommand::Draw {
        vertex_start: first,
        vertex_count: count,
        instance_count: 1,
    }
}

impl Edits {
    pub(super) fn new(frame: &LoweredFrame, budget: usize) -> Option<Self> {
        let [coverage, canvas] = frame.passes.as_slice() else {
            return None;
        };
        let original = canvas.commands.iter().find_map(|cmd| match cmd {
            DrawCommand::SetVertexBuffer { buffer, offset: 0 } => Some(*buffer),
            _ => None,
        })?;
        if !matches!(canvas.commands.last(), Some(DrawCommand::Draw { .. })) {
            return None;
        }
        Some(Self {
            original,
            coverage: coverage.commands.iter().find_map(|command| match command {
                DrawCommand::SetVertexBuffer { buffer, offset: 0 } => Some(*buffer),
                _ => None,
            }),
            commands: canvas.commands.len() - 1,
            mask_commands: coverage.commands.len(),
            budget,
            buffer: None,
            data: Streams::default(),
            runs: Vec::new(),
            styles: super::styles::Styles::default(),
            exposure: None,
            uploaded: Uploaded::default(),
            bytes_written: 0,
            draws_written: 0,
        })
    }

    pub(super) fn set_budget(&mut self, bytes: usize) -> bool {
        if self.buffer.is_some_and(|(_, capacity)| capacity > bytes) {
            return false;
        }
        self.budget = bytes;
        true
    }

    fn reset(&mut self) {
        self.exposure = None;
        self.uploaded = Uploaded::default();
        self.data.bands.clear();
        self.data.solid.clear();
        self.data.counts.clear();
        self.runs.clear();
    }

    fn emit(&mut self, edited: bool, first: u32, end: u32) {
        if first >= end {
            return;
        }
        if let Some(last) = self.runs.last_mut() {
            if last.edited == edited && last.end == first {
                last.end = end;
                return;
            }
        }
        self.runs.push(Run { edited, first, end });
    }

    fn upload(
        &mut self,
        backend: &mut (impl RendererBackend + ?Sized),
    ) -> Result<Option<(BufferHandle, u64)>, BackendError> {
        // Bands grow from the front and coverage from the back. Coverage
        // uses additive, non-overlapping masks, so prepending complete
        // ranges leaves existing IDs and both vertex offsets intact.
        let solid = self.data.solid.len();
        let bands = self.data.bands.len();
        let draws = self.data.counts.len();
        let bytes = solid + bands;
        self.bytes_written = 0;
        self.draws_written = 0;
        if bytes == 0 {
            return Ok(None);
        }
        let (buffer, capacity) = match self.buffer {
            Some(pair) if pair.1 >= bytes => pair,
            _ => {
                if let Some((old, _)) = self.buffer.take() {
                    backend.destroy_buffer(old)?;
                }
                let capacity = bytes
                    .checked_next_power_of_two()
                    .unwrap_or(bytes)
                    .min(self.budget)
                    & !3;
                let handle = backend.create_buffer(&BufferDesc {
                    size: capacity as u64,
                    usage: BufferUsage::Vertex,
                })?;
                self.uploaded = Uploaded::default();
                self.buffer = Some((handle, capacity));
                (handle, capacity)
            }
        };
        let offset = (capacity - solid) as u64;
        let previous = &self.uploaded;
        if previous.solid < solid {
            backend.update_buffer(buffer, offset, &self.data.solid[previous.solid..])?;
        }
        if previous.bands < bands {
            backend.update_buffer(
                buffer,
                previous.bands as u64,
                &self.data.bands[previous.bands..],
            )?;
        }
        self.bytes_written = bytes - previous.solid - previous.bands;
        self.draws_written = draws - previous.draws;
        self.uploaded = Uploaded {
            solid,
            bands,
            draws,
        };
        Ok(Some((buffer, offset)))
    }

    pub(super) fn apply(
        &mut self,
        backend: &mut (impl RendererBackend + ?Sized),
        frame: &mut LoweredFrame,
    ) -> Result<Option<[f32; 4]>, BackendError> {
        let edit = self.upload(backend)?;
        let (patches, tint) = self.styles.apply(backend, self.original)?;
        self.bytes_written += patches;
        self.draws_written += patches;
        // new() verifies the two passes and the permanent prefix.
        let coverage = &mut frame.passes[0].commands;
        coverage.truncate(self.mask_commands);
        if let Some((buffer, offset)) = edit.filter(|_| !self.data.solid.is_empty()) {
            coverage.push(DrawCommand::SetVertexBuffer { buffer, offset });
            coverage.push(draw(
                0,
                coverage_vertices(self.data.solid.len()).ok_or_else(|| {
                    BackendError::new(BackendErrorKind::Internal, "too many edited mask vertices")
                })?,
            ));
        }
        let commands = &mut frame.passes[1].commands;
        commands.truncate(self.commands);
        let mut edited = false;
        for run in &self.runs {
            if edited != run.edited {
                edited = run.edited;
                let (buffer, offset) = if edited {
                    let (buffer, _) = edit.ok_or_else(|| {
                        BackendError::new(
                            BackendErrorKind::Internal,
                            "missing edited vertex stream",
                        )
                    })?;
                    (buffer, 0)
                } else {
                    (self.original, 0)
                };
                commands.push(DrawCommand::SetVertexBuffer { buffer, offset });
            }
            commands.push(draw(run.first, run.end - run.first));
        }
        Ok(tint)
    }

    pub(super) fn upload_size(&self) -> usize {
        self.bytes_written
    }

    pub(super) fn updated_draws(&self) -> usize {
        self.draws_written
    }

    /// Refill an existing pair of buffers, dropping any previous overlay
    /// commands. A different view may select another vertex layout.
    pub(super) fn refill(
        &mut self,
        backend: &mut (impl RendererBackend + ?Sized),
        frame: &mut LoweredFrame,
        solids: &[&[u8]],
        bands: &[&[u8]],
        vertices: u32,
        program: ShaderProgram,
    ) -> Result<(), BackendError> {
        let mut write = |target: BufferHandle, parts: &[&[u8]]| {
            let mut offset = 0;
            for part in parts {
                backend.update_buffer(target, offset, part)?;
                offset += part.len() as u64;
            }
            Ok::<_, BackendError>(offset as usize)
        };
        let [coverage, canvas] = frame.passes.as_mut_slice() else {
            return Err(BackendError::new(
                BackendErrorKind::Internal,
                "invalid canvas passes",
            ));
        };
        coverage.commands.truncate(self.mask_commands);
        if let Some(buffer) = self.coverage {
            let bytes = write(buffer, solids)?;
            let count = coverage_vertices(bytes).ok_or_else(|| {
                BackendError::new(BackendErrorKind::Internal, "too many mask vertices")
            })?;
            let Some(command @ DrawCommand::Draw { .. }) = coverage.commands.last_mut() else {
                return Err(BackendError::new(
                    BackendErrorKind::Internal,
                    "invalid coverage commands",
                ));
            };
            *command = draw(0, count);
        }
        write(self.original, bands)?;
        canvas.commands.truncate(self.commands);
        let Some(DrawCommand::SetPipeline(key)) = canvas
            .commands
            .iter_mut()
            .find(|command| matches!(command, DrawCommand::SetPipeline(_)))
        else {
            return Err(BackendError::new(
                BackendErrorKind::Internal,
                "missing canvas pipeline",
            ));
        };
        key.program = program;
        canvas.commands.push(draw(0, vertices));
        self.styles = super::styles::Styles::default();
        self.reset();
        Ok(())
    }

    pub(super) fn release(
        self,
        backend: &mut (impl RendererBackend + ?Sized),
    ) -> Result<(), BackendError> {
        if let Some((handle, _)) = self.buffer {
            backend.destroy_buffer(handle)?;
        }
        Ok(())
    }
}

impl PreparedPan {
    pub(super) fn select(
        &mut self,
        plan: &FramePlan,
        viewport: &Viewport,
        resources: &dyn FrameResources,
        translation: &mut super::Translation,
    ) -> Option<()> {
        let edits = &mut self.edits;
        // Take the overlay out until validation completes. A failed
        // selection must not publish partial data or dangling mask keys.
        let mut extra = edits.exposure.take().unwrap_or_else(|| {
            edits.reset();
            Exposure::new(self.masks.overlay())
        });
        if extra.compact(&mut edits.data.bands)? {
            edits.uploaded.bands = 0;
            edits.uploaded.draws = 0;
        }
        edits.runs.clear();
        edits.styles.begin(super::super::abi::canvas_stride(
            self.viewport.view() == stellar_scene::Transform2D::identity(),
        ));
        let retain = translation.source.is_some();
        let initial = edits.data.counts.len();
        let view = viewport.world_bounds();
        let occupied = edits.data.bands.len().checked_add(edits.data.solid.len())?;
        let mut available = edits.budget.checked_sub(occupied)?;
        let mut original = self.entries.iter().peekable();
        let mut scratch = super::geometry::Scratch::default();
        let (mut first, mut end, mut changed) = (0, 0, 0u32);
        for draw in ordered(plan)? {
            let actual = content(draw)?;
            let (node, fixed) = translation.resolve(actual)?;
            let z = node.z();
            while original.peek().is_some_and(|entry| entry.z < z) {
                let skipped = original.next()?;
                if skipped.fixed.is_some()
                    || (skipped.overlaps(&view) && (retain || !edits.styles.hide(end, skipped)))
                {
                    edits.emit(false, first, end);
                    first = skipped.end;
                }
                end = skipped.end;
            }
            let current = if original.peek().is_some_and(|entry| entry.z == z) {
                original.next()
            } else {
                None
            };
            if let Some(entry) = current.filter(|entry| entry.fixed == fixed && entry.matches(node))
            {
                end = entry.end;
                if let SceneContent::Image(primitive) = node.content() {
                    let data = resources.image(actual, primitive).ok()??;
                    if !Arc::ptr_eq(self.image.as_ref()?, &data) {
                        return None;
                    }
                }
                continue;
            }
            if let Some(entry) = current.filter(|entry| {
                !retain
                    && entry.fixed.is_none()
                    && edits.styles.repaint(end, entry, node, &self.output)
            }) {
                end = entry.end;
                continue;
            }
            edits.emit(false, first, end);
            if let Some(entry) = current {
                end = entry.end;
            }
            first = end;
            if retain {
                if let Some((start, end)) = extra.lookup(node, fixed?)? {
                    if let SceneContent::Image(primitive) = node.content() {
                        let data = resources.image(actual, primitive).ok()??;
                        if !Arc::ptr_eq(self.image.as_ref()?, &data) {
                            return None;
                        }
                    }
                    edits.emit(true, start, end);
                    continue;
                }
            }
            // A large jump is cheaper to prepare on workers. Limit the
            // number of new primitives, not previously uploaded geometry.
            if edits.data.counts.len() - initial >= MAX_SERIAL_EDITS {
                return None;
            }
            let (clip, mask) = extra
                .masks
                .clip(node, &self.viewport, fixed, Some(&self.masks))?;
            let image = if matches!(node.content(), SceneContent::Image(_)) {
                let data = image_sample(resources, actual, node)?;
                if !Arc::ptr_eq(self.image.as_ref()?, &data) {
                    return None;
                }
                Some([data.width, data.height])
            } else {
                None
            };
            let primitive = Primitive {
                node: Arc::clone(node),
                clip,
                mask,
                image_size: image,
            };
            primitive.append(
                &mut edits.data,
                &mut scratch,
                &self.output,
                &mut available,
                self.viewport.view(),
            )?;
            let count = *edits.data.counts.last()?;
            if retain {
                let (start, end) = extra.add(node, fixed?, count)?;
                edits.emit(true, start, end);
            } else {
                let next = changed.checked_add(count)?;
                edits.emit(true, changed, next);
                changed = next;
            }
        }
        edits.emit(false, first, end);
        if !edits.data.solid.is_empty()
            && (edits.coverage.is_none() || coverage_vertices(edits.data.solid.len()).is_none())
        {
            return None;
        }
        if retain {
            extra.finish();
            edits.exposure = Some(extra);
        }
        Some(())
    }
}
