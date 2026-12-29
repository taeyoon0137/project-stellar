//! Metal measurements. The CLI renders offscreen. The macOS measurement
//! build attaches a CAMetalLayer and records presentation separately.
mod display;

use std::cell::Cell;
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Instant;

use stellar_bench_fixtures::limits::VisibleFixture;
use stellar_renderer_core::backend::{
    CheckedBackend, DeviceConfig, EncodeOutcome, FrameId, RendererBackend, SurfaceConfig,
    SurfaceSize, TimestampQuery,
};
use stellar_renderer_core::color::WorkingColor;
use stellar_renderer_core::effects::fixture::ImageData;
use stellar_renderer_core::effects::lower::{lower_ops, OpsTarget};
use stellar_renderer_core::effects::pan::{CanvasCache, CanvasUpdate, CanvasWorkers};
use stellar_renderer_core::effects::scene::{encode_plan, EncodeError, FrameResources, GlyphShape};
use stellar_renderer_core::effects::window::{Bounds, EffectSpace};
use stellar_renderer_core::output_color::OutputColorPlan;
use stellar_renderer_core::pass_compiler::FramePlan;
use stellar_renderer_core::placeholder::{placeholder_texture, PlaceholderKind};
use stellar_renderer_core::render_graph::TextureFormat;
use stellar_renderer_metal::MetalBackend;
use stellar_runtime::worker_pool::{WorkerPool, WorkerPoolConfig};
use stellar_scene::node::{ImagePrimitive, SceneNode, TextPrimitive};
use stellar_scene::visibility::Viewport;
use stellar_scene::ColorSpace;
use stellar_storage::hash::ContentHash;

use super::file::ReplayFile;
use super::runner::{run_diagnostic, FrameObserver};

const FRAME_HEADER: &str = concat!(
    "scenario,cache,event,core_ns,graph_ns,paint_ns,",
    "lower_ns,encode_ns,graph_commands_ns,submit_ns,through_submit_ns,wait_ns,",
    "gpu_ns,passes,draws,placeholder_images,resident_bytes,pixels_sha256,",
    "path,shader_compiles,written_draws,vertex_bytes,binding_ns,binding_evaluated,binding_targets\n",
);

pub(super) struct Output<'a> {
    path: &'a str,
    readback: bool,
    first_frame: Option<&'a str>,
    diagnostic: super::runner::Diagnostic,
}

impl<'a> Output<'a> {
    pub(super) fn parse(path: &'a str, args: &'a [String]) -> Option<Self> {
        use super::runner::Diagnostic;
        let (diagnostic, rest) = match args {
            [flag, rest @ ..] if flag == "--bindings" => (Diagnostic::Bindings, rest),
            _ => (Diagnostic::Run, args),
        };
        let (readback, first_frame) = match rest {
            [] => (false, None),
            [flag] if flag == "--readback" => (true, None),
            [flag, path] if flag == "--readback" && !path.starts_with("--") => {
                (true, Some(path.as_str()))
            }
            _ => return None,
        };
        Some(Self {
            path,
            readback,
            first_frame,
            diagnostic,
        })
    }
}

// The generated documents contain image references, but no asset bytes.
// Exercise texture upload and sampling with the renderer's missing-asset tile.
struct Resources {
    tile: Arc<ImageData>,
    images: Cell<usize>,
}

impl Resources {
    fn new() -> Self {
        let tile = placeholder_texture(PlaceholderKind::Missing);
        Self {
            tile: Arc::new(ImageData {
                width: tile.width(),
                height: tile.height(),
                space: tile.color_space(),
                texels: tile
                    .pixels()
                    .chunks_exact(4)
                    .map(|v| [v[0], v[1], v[2], v[3]])
                    .collect(),
            }),
            images: Cell::new(0),
        }
    }
}

impl FrameResources for Resources {
    fn image(
        &self,
        _: &SceneNode,
        _: &ImagePrimitive,
    ) -> Result<Option<Arc<ImageData>>, EncodeError> {
        self.images.set(self.images.get() + 1);
        Ok(Some(Arc::clone(&self.tile)))
    }

    fn text(
        &self,
        node: &SceneNode,
        _: &TextPrimitive,
    ) -> Result<Option<Vec<GlyphShape>>, EncodeError> {
        Err(EncodeError::Unsupported {
            node: node.source(),
            what: "no glyph outlines in replay fixtures",
        })
    }
}

struct Probe<'a> {
    backend: CheckedBackend<MetalBackend>,
    target: OpsTarget,
    assets: Resources,
    workers: Option<Arc<WorkerPool>>,
    cache: Option<CanvasCache>,
    started: Instant,
    first_submit_ns: u128,
    file: &'a ReplayFile,
    sequence: u64,
    readback: bool,
    first_frame: Option<&'a str>,
    rows: String,
    display: Option<display::Host>,
}

impl FrameObserver for Probe<'_> {
    fn begin_input(&mut self, index: usize) -> Result<(), String> {
        if let Some(host) = &mut self.display {
            host.receive(index)?;
        }
        Ok(())
    }

    fn workers(&self) -> Option<Arc<WorkerPool>> {
        self.workers.clone()
    }

    fn draw(
        &mut self,
        plan: &FramePlan,
        viewport: &Viewport,
        sample: Option<usize>,
        core_ns: u64,
        graph_ns: u64,
        timing: &super::runner::FrameTiming,
    ) -> Result<(), String> {
        if let Some(diagnostic) = plan.effect_diagnostics.first() {
            return Err(format!("unsupported effect: {}", diagnostic.code()));
        }
        self.sequence += 1;
        self.assets.images.set(0);
        let start = Instant::now();
        let backend = &mut self.backend;
        let stream = match &mut self.cache {
            Some(cache) => cache
                .prepare(
                    backend,
                    plan,
                    viewport,
                    &self.assets,
                    self.workers
                        .as_deref()
                        .map(|pool| pool as &dyn CanvasWorkers),
                )
                .map_err(|error| error.to_string())?,
            None => None,
        };
        let prepared;
        let transient;
        let stats;
        let lowered = if let Some((update, frame)) = stream {
            stats = Some(update);
            prepared = Instant::now();
            transient = None;
            frame
        } else {
            stats = None;
            self.assets.images.set(0);
            let ops = encode_plan(plan, viewport, &self.assets).map_err(|e| e.to_string())?;
            prepared = Instant::now();
            transient = Some(lower_ops(backend, &self.target, &ops).map_err(|e| e.to_string())?);
            transient.as_ref().expect("fresh lowering")
        };
        let built = Instant::now();
        let result = (|| -> Result<(), String> {
            // Check the full alias layout before allocating a large group of
            // transient targets. Avoid a partial allocation on oversized frames.
            let memory = backend.inner().memory_usage();
            let transient = backend
                .inner()
                .graph_transient_bytes(&lowered.graph)
                .map_err(|e| e.to_string())?;
            if transient > memory.budget_bytes {
                return Err(format!(
                    "frame needs {transient} transient bytes, device budget is {}",
                    memory.budget_bytes
                ));
            }
            let mut request = lowered.request(FrameId(self.sequence));
            let surface;
            if self.display.is_some() {
                surface = display::surface(&request)?;
                request.graph = &surface.0;
                request.imports = &surface.1;
            }
            let frame = backend.encode(&request).map_err(|e| e.to_string())?;
            let encoded = Instant::now();
            let EncodeOutcome::Encoded(frame) = frame else {
                return Err("Metal frame skipped".into());
            };
            if self.display.is_some() {
                backend
                    .schedule_present(&frame)
                    .map_err(|e| e.to_string())?;
            }
            let submission = backend.submit(frame).map_err(|e| e.to_string())?;
            let submitted = Instant::now();
            let input_to_submit = self.display.as_ref().map(display::Host::elapsed);
            if self.sequence == 1 {
                self.first_submit_ns = (submitted - self.started).as_nanos();
            }
            backend.inner_mut().wait_idle().map_err(|e| e.to_string())?;
            let completed = Instant::now();
            let presentation = match &self.display {
                Some(host) => Some(host.presented()?),
                None => None,
            };
            let Some(event) = sample else { return Ok(()) };
            if presentation == Some(0) {
                return Err("The compositor did not display this frame".into());
            }
            let gpu = match backend
                .query_timestamps(submission)
                .map_err(|e| e.to_string())?
            {
                TimestampQuery::Ready(t) => t.total_nanos.to_string(),
                TimestampQuery::Pending | TimestampQuery::Unsupported => String::new(),
            };
            let pixels = if self.readback {
                let bytes = backend
                    .inner_mut()
                    .read_texture(lowered.target)
                    .map_err(|e| e.to_string())?;
                if let Some(path) = self.first_frame.take() {
                    super::write_new(path, &bytes)?;
                }
                ContentHash::compute(&bytes).digest_hex()
            } else {
                String::new()
            };
            let (path, written_draws, vertex_bytes) = match stats {
                Some(stats) => {
                    let path = match stats.update {
                        CanvasUpdate::Prepared => "prepared",
                        CanvasUpdate::Refilled => "refilled",
                        CanvasUpdate::Reused => "reused",
                    };
                    (
                        path,
                        stats.written_draws.to_string(),
                        stats.vertex_bytes.to_string(),
                    )
                }
                None => ("fresh", String::new(), String::new()),
            };
            let commands = (encoded - start).as_nanos();
            let graph_commands = u128::from(graph_ns) + commands;
            let super::runner::FrameTiming {
                binding,
                evaluated,
                targets,
                ..
            } = timing;
            let through_submit = u128::from(core_ns) + (submitted - start).as_nanos();
            let extra = match (input_to_submit, presentation) {
                (Some(submit), Some(present)) => format!(",{submit},{present}"),
                _ => String::new(),
            };
            writeln!(
                self.rows,
                "{},{},{event},{core_ns},{graph_ns},{},{},{},{graph_commands},{},{through_submit},{},{gpu},{},{},{},{},{pixels},{path},{},{written_draws},{vertex_bytes},{binding},{evaluated},{targets}{extra}",
                self.file.scenario.name(), self.file.cache.name(),
                (prepared - start).as_nanos(),
                (built - prepared).as_nanos(),
                (encoded - built).as_nanos(),
                (submitted - encoded).as_nanos(),
                (completed - submitted).as_nanos(),
                lowered.graph.order().len(),
                lowered.draw_count(),
                self.assets.images.get(),
                backend.inner().memory_usage().resident_bytes,
                backend.inner().shader_compile_count(),
            ).map_err(|e| e.to_string())
        })();
        let released = transient
            .map_or(Ok(()), |f| f.release(backend))
            .map_err(|e| e.to_string());
        result.and(released)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Cache,
    Fresh,
    Prewarm,
}

pub(super) struct Device {
    display: Option<display::Host>,
    backend: CheckedBackend<MetalBackend>,
    target: OpsTarget,
    mode: Mode,
    pipeline_setup_ns: u128,
}

pub(super) fn open(file: &ReplayFile, mode: Mode) -> Result<Device, String> {
    configure(file, mode, MetalBackend::headless(), None)
}

fn configure(
    file: &ReplayFile,
    mode: Mode,
    backend: MetalBackend,
    display: Option<display::Host>,
) -> Result<Device, String> {
    let (w, h) = file.viewport;
    if w.fract() != 0.0 || h.fract() != 0.0 {
        return Err("Metal replay requires a whole-pixel viewport".into());
    }
    let (width, height) = (w as u32, h as u32);
    let format = TextureFormat::Bgra8Unorm;
    let mut backend = CheckedBackend::new(backend);
    let caps = backend
        .init(&DeviceConfig {
            surface: SurfaceConfig {
                size: SurfaceSize { width, height },
                format,
                color_space: ColorSpace::Srgb,
            },
            frames_in_flight: 1,
            timestamps: true,
        })
        .map_err(|e| e.to_string())?;
    if width.max(height) > caps.max_texture_dimension {
        return Err("viewport exceeds Metal texture limit".into());
    }
    let target = OpsTarget {
        plan: OutputColorPlan::negotiate(ColorSpace::Srgb, &caps),
        width,
        height,
        format,
        clear: WorkingColor::premultiplied([0.0; 4]),
        origin: [0, 0],
        space: EffectSpace {
            canvas: Bounds::of_size(width, height),
            max_side: caps.max_texture_dimension,
        },
    };

    let mut pipeline_setup_ns = 0;
    if mode == Mode::Prewarm {
        let started = Instant::now();
        backend
            .inner_mut()
            .prepare_canvas(format)
            .map_err(|e| e.to_string())?;
        pipeline_setup_ns = started.elapsed().as_nanos();
    }
    Ok(Device {
        display,
        backend,
        target,
        mode,
        pipeline_setup_ns,
    })
}

impl Device {
    pub(super) fn run(
        self,
        file: &ReplayFile,
        fixture: &VisibleFixture,
        output: Output<'_>,
        started: Instant,
    ) -> Result<(), String> {
        let Output {
            path,
            readback,
            first_frame,
            diagnostic,
        } = output;
        if let Some(taken) = std::iter::once(path)
            .chain(first_frame)
            .find(|file| std::path::Path::new(file).exists())
        {
            return Err(format!("output already exists: {taken}"));
        }
        if first_frame == Some(path) {
            return Err("use separate files for frame measurements and pixels".into());
        }

        let Self {
            display,
            backend,
            target,
            mode,
            pipeline_setup_ns,
        } = self;
        let cache = (mode != Mode::Fresh).then(|| {
            CanvasCache::new(
                target,
                backend.inner().memory_usage().budget_bytes as usize / 8,
            )
            .with_translations(SceneNode::translation_source)
        });
        let mut probe = Probe {
            backend,
            target,
            file,
            readback,
            first_frame,
            assets: Resources::new(),
            workers: cache
                .as_ref()
                .and_then(|_| WorkerPool::new(WorkerPoolConfig::for_available_parallelism()).ok())
                .map(Arc::new),
            started,
            first_submit_ns: 0,
            cache,
            sequence: 0,
            rows: if display.is_some() {
                format!(
                    "{},app_submit_ns,app_presented_ns\n",
                    FRAME_HEADER.trim_end()
                )
            } else {
                String::from(FRAME_HEADER)
            },
            display,
        };
        let run = run_diagnostic(file, fixture, None, diagnostic, Some(&mut probe));
        if let Some(cache) = &mut probe.cache {
            cache.clear(&mut probe.backend).map_err(|e| e.to_string())?;
        }
        let run = run?;
        super::write_new(path, probe.rows.as_bytes())?;
        let path_kind = if probe.display.is_some() {
            "AppKit replay with presentation"
        } else {
            "offscreen, no presentation"
        };
        println!("{} Metal frames ({path_kind}), placeholder images. GPU time is blank if unavailable. Saved {path}", run.traces.len());
        println!(
            "pipeline_setup_ns={pipeline_setup_ns} fixture_to_first_submit_ns={}",
            probe.first_submit_ns
        );
        Ok(())
    }
}
