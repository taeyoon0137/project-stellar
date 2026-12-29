//! The macOS measurement host runs the same replay on a real drawable.
//! Input receipt, submission and presentation all use the Core Animation clock.
use super::{configure, MetalBackend, Mode, Output, ReplayFile};
use std::{ffi::c_void, ptr::NonNull, time::Instant};
use stellar_renderer_core::{
    backend::{FrameEncodeRequest, ImportBinding, ImportTarget},
    render_graph::{CompiledRenderGraph, ImportKind, ResourceLifetime, TextureDesc},
};

pub(super) struct Host {
    receive_event: extern "C" fn(usize) -> f64,
    now: extern "C" fn() -> f64,
    wait_presented: extern "C" fn() -> f64,
    start: f64,
}

impl Host {
    pub(super) fn receive(&mut self, index: usize) -> Result<(), String> {
        self.start = (self.receive_event)(index);
        if self.start <= 0.0 {
            return Err("AppKit did not deliver the replay event".into());
        }
        Ok(())
    }

    pub(super) fn elapsed(&self) -> u64 {
        (((self.now)() - self.start) * 1e9) as u64
    }

    pub(super) fn presented(&self) -> Result<u64, String> {
        let end = (self.wait_presented)();
        if end == 0.0 {
            return Ok(0);
        }
        if end <= self.start {
            return Err("No presentation timestamp for the submitted drawable".into());
        }
        Ok(((end - self.start) * 1e9) as u64)
    }
}

pub(super) fn surface(
    request: &FrameEncodeRequest<'_>,
) -> Result<(CompiledRenderGraph, Vec<ImportBinding>), String> {
    let mut graph = request.graph.graph().clone();
    let output = graph.output.ok_or("missing canvas output")?.resource;
    let resource = &mut graph.resources[output.0 as usize];
    resource.lifetime = ResourceLifetime::Imported(ImportKind::Surface);
    resource.desc = TextureDesc::surface(resource.desc.format);
    let mut imports = request.imports.to_vec();
    imports
        .iter_mut()
        .find(|b| b.resource == output)
        .ok_or("missing canvas binding")?
        .target = ImportTarget::Surface;
    Ok((graph.compile().map_err(|e| format!("{e:?}"))?, imports))
}

/// # Safety
/// The host owns a live CAMetalLayer for the duration of this call and
/// supplies synchronous callbacks valid on the render thread.
#[no_mangle]
pub unsafe extern "C" fn stellar_present_replay(
    layer: *mut c_void,
    receive_event: extern "C" fn(usize) -> f64,
    now: extern "C" fn() -> f64,
    wait_presented: extern "C" fn() -> f64,
) -> i32 {
    let result = std::panic::catch_unwind(|| -> Result<(), String> {
        let args: Vec<_> = std::env::args().skip(1).collect();
        let [input, path] = args.as_slice() else {
            return Err("Usage: Stellar <file.replay> <new.csv>".into());
        };
        let file = ReplayFile::parse(&std::fs::read_to_string(input).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        let layer = NonNull::new(layer).ok_or("missing CAMetalLayer")?;
        // SAFETY: the Swift host keeps its layer attached until the replay returns.
        let backend = unsafe { MetalBackend::with_layer(layer, Default::default()) }
            .map_err(|e| e.to_string())?;
        let host = Host {
            receive_event,
            now,
            wait_presented,
            start: 0.0,
        };
        let started = Instant::now();
        let device = configure(&file, Mode::Prewarm, backend, Some(host))?;
        let fixture = super::super::load_fixture(&file.fixture).map_err(|e| format!("{e:?}"))?;
        let output = Output::parse(path, &[]).ok_or("invalid output")?;
        device.run(&file, &fixture, output, started)
    });
    match result {
        Ok(Ok(())) => 0,
        Ok(Err(error)) => {
            eprintln!("{error}");
            1
        }
        Err(_) => 1,
    }
}
