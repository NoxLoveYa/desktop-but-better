//! wgpu side: one instance/device for both windows, the bubble's premultiplied-alpha
//! DirectComposition surface, the per-size scene (backdrop texture + glass / reference
//! renderers), GPU pass timing, and the offscreen render used by the PNG exports.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

use glass_shader::{
    blur::BlurPipeline,
    glass::{GlassPipeline, GlassRenderer, OutputMode},
    gpu::{Gpu, FORMAT},
    layers::LayerPipelines,
    reference::{ReferenceLayer, ReferenceLayerPipeline, ReferencePipeline, ReferenceRenderer},
};
use winit::window::Window;

use crate::{
    demo::{DemoFacts, LayersDemo},
    settings::{Card, Settings},
};

/// Smallest transparent frame between the glass and the window edge.
pub const MIN_STAGE_PX: u32 = 48;

/// Transparent frame between the glass and the window edge: the resolved draw margin plus
/// the pixels the blur reads beyond the draw rect (`Resolved::blur_reach_px`), never less
/// than `MIN_STAGE_PX`. With that much frame the backdrop texture can be the window rect
/// itself: the window pixels and the captured pixels line up 1:1, the shader needs no extra
/// offsets, and the blur never samples past the capture (where clamp-to-edge would repeat
/// the edge). It follows the resolved blur, so it changes with Appearance, the glass size
/// and the blur switch (25 / 29 / 151 px beyond the glass at 400x160, appearance 0 / 0.5 / 1).
pub fn stage_px(settings: &Settings) -> u32 {
    let r = settings.effective_glass().resolve();
    (r.margin + r.blur_reach_px()).max(MIN_STAGE_PX)
}

/// Size of the bubble window: the glass plus the stage on every side.
pub fn window_size(settings: &Settings) -> [u32; 2] {
    let glass = settings.glass_size();
    let stage = stage_px(settings);
    [glass[0] + 2 * stage, glass[1] + 2 * stage]
}

/// The backdrop texture format: captures are BGRA, the shaders sample it as RGBA.
pub const BACKDROP_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

pub struct Gfx {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub gpu: Gpu,
    pub glass: GlassPipeline,
    pub blur: BlurPipeline,
    pub reference: ReferencePipeline,
    pub reference_layer: ReferenceLayerPipeline,
    /// Pipelines of the layers demo's scenes (built once, shared by every rebuilt scene).
    pub layers: LayerPipelines,
    pub timer: GpuTimer,
}

pub struct SurfaceWin {
    pub surface: wgpu::Surface<'static>,
    pub config: wgpu::SurfaceConfiguration,
}

/// How the bubble reaches the screen, reported in the panel.
#[derive(Clone, Debug)]
pub struct PresentInfo {
    pub adapter: String,
    pub backend: String,
    pub alpha_mode: String,
    pub format: String,
    pub present_mode: String,
    pub timestamps: bool,
}

impl Gfx {
    /// Creates the instance with DirectComposition presentation (`DxgiFromVisual`), the
    /// bubble's surface, then an adapter and device that can present to it.
    pub fn new(bubble: Arc<Window>) -> Result<(Self, SurfaceWin, PresentInfo), String> {
        let mut options = wgpu::BackendOptions::from_env_or_default();
        // Swap chains made from a DirectComposition visual: the only way wgpu's DX12
        // backend offers premultiplied alpha.
        options.dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            backend_options: options,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = instance
            .create_surface(bubble.clone())
            .map_err(|e| format!("create bubble surface: {e}"))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .map_err(|e| format!("no adapter: {e}"))?;
        let timestamps = adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("glass-preview"),
            required_features: if timestamps {
                wgpu::Features::TIMESTAMP_QUERY
            } else {
                wgpu::Features::empty()
            },
            ..Default::default()
        }))
        .map_err(|e| format!("no device: {e}"))?;
        let info = adapter.get_info();
        let gpu = Gpu::from_parts(device, queue, info.clone(), timestamps);

        let caps = surface.get_capabilities(&adapter);
        if !caps.formats.contains(&FORMAT) {
            return Err(format!(
                "surface does not offer {FORMAT:?}: {:?}",
                caps.formats
            ));
        }
        if !caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
        {
            return Err(format!(
                "surface does not offer premultiplied alpha: {:?}",
                caps.alpha_modes
            ));
        }
        let size = bubble.inner_size();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: FORMAT,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 1,
            alpha_mode: wgpu::CompositeAlphaMode::PreMultiplied,
            view_formats: vec![],
            color_space: wgpu::SurfaceColorSpace::Srgb,
        };
        surface.configure(&gpu.device, &config);

        let present = PresentInfo {
            adapter: info.name.clone(),
            backend: format!("{:?}", info.backend),
            alpha_mode: format!("{:?}", config.alpha_mode),
            format: format!("{:?}", config.format),
            present_mode: format!("{:?}", config.present_mode),
            timestamps,
        };
        let gfx = Self {
            glass: GlassPipeline::new(&gpu.device, OutputMode::Composite),
            blur: BlurPipeline::new(&gpu.device),
            reference: ReferencePipeline::new(&gpu.device),
            reference_layer: ReferenceLayerPipeline::new(&gpu.device),
            layers: LayerPipelines::new(&gpu.device, &gpu.queue),
            timer: GpuTimer::new(&gpu),
            instance,
            adapter,
            gpu,
        };
        Ok((gfx, SurfaceWin { surface, config }, present))
    }

    /// A surface for an ordinary opaque window (the control panel).
    pub fn panel_surface(
        &self,
        window: Arc<Window>,
    ) -> Result<(SurfaceWin, wgpu::TextureFormat), String> {
        let surface = self
            .instance
            .create_surface(window.clone())
            .map_err(|e| format!("create panel surface: {e}"))?;
        let caps = surface.get_capabilities(&self.adapter);
        // egui wants a gamma-space format.
        let format = [
            wgpu::TextureFormat::Bgra8Unorm,
            wgpu::TextureFormat::Rgba8Unorm,
        ]
        .into_iter()
        .find(|f| caps.formats.contains(f))
        .ok_or("panel surface has no 8-bit unorm format")?;
        let alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
            wgpu::CompositeAlphaMode::Opaque
        } else {
            caps.alpha_modes[0]
        };
        let size = window.inner_size();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 1,
            alpha_mode,
            view_formats: vec![],
            color_space: wgpu::SurfaceColorSpace::Srgb,
        };
        surface.configure(&self.gpu.device, &config);
        Ok((SurfaceWin { surface, config }, format))
    }
}

impl SurfaceWin {
    pub fn resize(&mut self, device: &wgpu::Device, w: u32, h: u32) {
        let (w, h) = (w.max(1), h.max(1));
        if (self.config.width, self.config.height) != (w, h) {
            self.config.width = w;
            self.config.height = h;
            self.surface.configure(device, &self.config);
        }
    }

    pub fn reconfigure(&self, device: &wgpu::Device) {
        self.surface.configure(device, &self.config);
    }
}

/// Colour the bubble's layer is cleared to: the test card, or transparent.
fn clear_colour(settings: &Settings) -> wgpu::Color {
    match settings.card.clear_rgb() {
        Some([r, g, b]) => wgpu::Color {
            r: f64::from(r),
            g: f64::from(g),
            b: f64::from(b),
            a: 1.0,
        },
        None => wgpu::Color::TRANSPARENT,
    }
}

/// Per-size resources: the backdrop texture (the captured window rect), the reworked glass
/// renderer and the reference renderer with its layer adapter, and the layers demo when it is
/// switched on. All are kept in step with the settings; the active one is chosen at draw time.
pub struct Scene {
    pub size: [u32; 2],
    pub backdrop: wgpu::Texture,
    /// Which backdrop (`Running::backdrop_gen`) the texture holds; 0 = none or a test card.
    /// Only the per-frame log reads it.
    pub gen: u64,
    glass: GlassRenderer,
    reference: ReferenceRenderer,
    reference_layer: ReferenceLayer,
    /// The layers demo: built when `layers_demo` is on, dropped when it is off.
    demo: Option<LayersDemo>,
    has_backdrop: bool,
}

impl Scene {
    pub fn new(gfx: &Gfx, size: [u32; 2], settings: &Settings) -> Self {
        let gpu = &gfx.gpu;
        let backdrop = gpu.backdrop_texture("backdrop", size[0], size[1], BACKDROP_FORMAT);
        let centre = [(size[0] / 2) as i32, (size[1] / 2) as i32];
        let glass = Self::build_glass(gfx, &backdrop, centre, settings);
        let (reference, reference_layer) = Self::build_reference(gfx, &backdrop, centre, settings);
        let demo = Self::demo_wanted(settings)
            .then(|| LayersDemo::new(gfx, &backdrop, size, clear_colour(settings), settings));
        Self {
            size,
            backdrop,
            gen: 0,
            glass,
            reference,
            reference_layer,
            demo,
            has_backdrop: false,
        }
    }

    /// The demo scene exists while its checkbox is on (the reference shader cannot run with it).
    fn demo_wanted(settings: &Settings) -> bool {
        settings.layers_demo && !settings.use_reference
    }

    /// The demo draws the frame: it exists, and the self-test's probe (which always takes the
    /// plain path) is not showing.
    pub fn demo_in_use(&self, settings: &Settings) -> bool {
        self.demo.is_some() && settings.card != Card::Probe && !settings.use_reference
    }

    /// What the plan of the demo scene looks like, for the panel; `None` when it is not drawing.
    pub fn demo_facts(&self, settings: &Settings) -> Option<DemoFacts> {
        self.demo
            .as_ref()
            .filter(|_| self.demo_in_use(settings))
            .map(LayersDemo::facts)
    }

    fn centre(&self) -> [i32; 2] {
        [(self.size[0] / 2) as i32, (self.size[1] / 2) as i32]
    }

    fn build_glass(
        gfx: &Gfx,
        backdrop: &wgpu::Texture,
        centre: [i32; 2],
        settings: &Settings,
    ) -> GlassRenderer {
        GlassRenderer::with_pipelines(
            &gfx.gpu,
            &gfx.glass,
            Some(&gfx.blur),
            backdrop,
            centre,
            &settings.effective_glass(),
            None,
        )
    }

    fn build_reference(
        gfx: &Gfx,
        backdrop: &wgpu::Texture,
        centre: [i32; 2],
        settings: &Settings,
    ) -> (ReferenceRenderer, ReferenceLayer) {
        let params = settings.ref_params();
        let renderer = ReferenceRenderer::with_pipeline(
            &gfx.gpu,
            &gfx.reference,
            backdrop,
            centre,
            settings.glass_size(),
            &params,
        );
        let layer = ReferenceLayer::new(
            &gfx.gpu,
            &gfx.reference_layer,
            &renderer,
            backdrop,
            &params,
            settings.glass.debug_rect,
        );
        (renderer, layer)
    }

    /// Brings the renderers in line with the settings: a uniform write when only look
    /// values changed, a rebuild (cached pipelines, new small textures) when the size, the
    /// blur kernel or the margin changed.
    pub fn sync(&mut self, gfx: &Gfx, settings: &Settings) {
        match (&mut self.demo, Self::demo_wanted(settings)) {
            (None, true) => {
                self.demo = Some(LayersDemo::new(
                    gfx,
                    &self.backdrop,
                    self.size,
                    clear_colour(settings),
                    settings,
                ));
            }
            (Some(_), false) => self.demo = None,
            (Some(demo), true) => demo.sync(&gfx.gpu, settings, clear_colour(settings)),
            (None, false) => {}
        }
        if self.demo_in_use(settings) {
            // The plain renderers are idle: the sync that ends the demo (or the probe) brings
            // them up to date before they draw again.
            return;
        }
        let params = settings.effective_glass();
        if self.glass.needs_rebuild(&params) {
            self.glass = Self::build_glass(gfx, &self.backdrop, self.centre(), settings);
        } else {
            self.glass.set_params(&gfx.gpu.queue, &params);
        }
        let size = settings.glass_size();
        if [self.reference.rect.w, self.reference.rect.h] != size {
            let (r, l) = Self::build_reference(gfx, &self.backdrop, self.centre(), settings);
            self.reference = r;
            self.reference_layer = l;
        } else {
            let ref_params = settings.ref_params();
            self.reference.set_params(&gfx.gpu.queue, &ref_params);
            self.reference_layer
                .set_params(&gfx.gpu.queue, &ref_params, settings.glass.debug_rect);
        }
    }

    /// `bgra` must be exactly the backdrop size.
    pub fn upload(&mut self, gfx: &Gfx, bgra: &[u8]) {
        let [w, h] = self.size;
        debug_assert_eq!(bgra.len(), (w * h * 4) as usize);
        gfx.gpu.queue.write_texture(
            self.backdrop.as_image_copy(),
            bgra,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.has_backdrop = true;
        if let Some(demo) = &mut self.demo {
            demo.backdrop_changed();
        }
    }

    /// Brings the demo scene's GPU state up to date before a frame is recorded; a no-op when
    /// the demo is not drawing. `Ok(true)` when a frame must be drawn, `Ok(false)` when nothing
    /// changed since the last call (and the scene did no work).
    pub fn prepare(&mut self, gfx: &Gfx, settings: &Settings) -> Result<bool, String> {
        if !self.demo_in_use(settings) {
            return Ok(true);
        }
        match &mut self.demo {
            Some(demo) => demo
                .prepare(&gfx.gpu)
                .map_err(|e| format!("layers demo: {e}")),
            None => Ok(true),
        }
    }

    pub fn has_backdrop(&self) -> bool {
        self.has_backdrop
    }

    /// False while the window size and the glass size disagree (a resize is in flight):
    /// the draw rect would leave the target, which wgpu rejects.
    pub fn fits(&self, settings: &Settings) -> bool {
        let rect = settings
            .effective_glass()
            .draw_rect([self.centre()[0], self.centre()[1]]);
        rect.x >= 0
            && rect.y >= 0
            && rect.x as u32 + rect.w <= self.size[0]
            && rect.y as u32 + rect.h <= self.size[1]
            && settings.glass_size()[0] <= self.size[0]
            && settings.glass_size()[1] <= self.size[1]
    }

    /// Names of the timed passes of the active look, in slot order. Valid after `prepare`
    /// (the demo's plan decides its passes). Borrowed: nothing is allocated per frame.
    pub fn pass_names(&self, settings: &Settings) -> PassNames<'_> {
        if let Some(demo) = self.demo.as_ref().filter(|_| self.demo_in_use(settings)) {
            return PassNames::Plan(demo.passes());
        }
        PassNames::Fixed(if settings.use_reference {
            &["reference", "layer"]
        } else if self.glass.blur.is_some() {
            &["blur H", "blur V", "glass"]
        } else {
            &["glass"]
        })
    }

    /// Records the whole bubble: clear (transparent, or the test card), then the active look
    /// (the demo scene does its own clear). The target must be `size` pixels and
    /// `Rgba8Unorm`; the demo needs `prepare` first.
    pub fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        settings: &Settings,
        ts: Option<(&wgpu::QuerySet, u32)>,
    ) {
        if let Some(demo) = self.demo.as_ref().filter(|_| self.demo_in_use(settings)) {
            demo.encode(encoder, target, ts);
            return;
        }
        let clear = clear_colour(settings);
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        }));
        if settings.use_reference {
            self.reference.encode(encoder, ts);
            self.reference_layer.encode(encoder, target, ts);
        } else {
            self.glass.encode(encoder, target, ts);
        }
    }
}

/// The names of a frame's timed passes, borrowed from where they live (a static table for the
/// plain looks, the demo's plan for the layers demo).
#[derive(Clone, Copy)]
pub enum PassNames<'a> {
    Fixed(&'static [&'static str]),
    Plan(&'a [glass_shader::layers::PassLabel]),
}

impl PassNames<'_> {
    pub fn len(&self) -> usize {
        match self {
            PassNames::Fixed(n) => n.len(),
            PassNames::Plan(n) => n.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn iter(&self) -> impl Iterator<Item = &str> + '_ {
        let (fixed, plan): (&[&'static str], &[glass_shader::layers::PassLabel]) = match self {
            PassNames::Fixed(n) => (n, &[]),
            PassNames::Plan(n) => (&[], n),
        };
        fixed.iter().copied().chain(plan.iter().map(|n| &**n))
    }
}

/// Renders the scene into a fresh offscreen texture and reads it back: premultiplied RGBA8,
/// window-sized. The same passes as the screen, so it shows what the screen shows.
pub fn render_offscreen(
    gfx: &Gfx,
    scene: &mut Scene,
    settings: &Settings,
) -> Result<Vec<u8>, String> {
    scene.prepare(gfx, settings)?;
    let target = gfx.gpu.target("offscreen", scene.size[0], scene.size[1]);
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let mut encoder = gfx
        .gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    scene.encode(&mut encoder, &view, settings, None);
    gfx.gpu.queue.submit([encoder.finish()]);
    Ok(gfx.gpu.read_rgba8(&target))
}

/// What the screen shows: the premultiplied layer blended over the captured backdrop.
/// Output is opaque RGBA8.
pub fn composite_over(layer: &[u8], backdrop_bgra: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(layer.len());
    for (l, b) in layer
        .as_chunks::<4>()
        .0
        .iter()
        .zip(backdrop_bgra.as_chunks::<4>().0.iter())
    {
        let inv = 255 - u32::from(l[3]);
        // Backdrop is BGRA; the layer is RGBA.
        let back = [b[2], b[1], b[0]];
        for c in 0..3 {
            let v = u32::from(l[c]) * 255 + u32::from(back[c]) * inv;
            out.push(((v + 127) / 255).min(255) as u8);
        }
        out.push(255);
    }
    out
}

/// Swaps BGRA to RGBA and forces alpha to 255 (captures may carry alpha 0).
pub fn bgra_to_rgba_opaque(bgra: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bgra.len());
    for p in bgra.as_chunks::<4>().0 {
        out.extend_from_slice(&[p[2], p[1], p[0], 255]);
    }
    out
}

/// A pass name and its GPU time in microseconds.
pub type PassTime = (Arc<str>, f64);

/// GPU time per pass from timestamp queries, read back one frame late without stalling:
/// while a readback is in flight the next frame just skips timing.
pub struct GpuTimer {
    queries: Option<wgpu::QuerySet>,
    resolve: wgpu::Buffer,
    readback: wgpu::Buffer,
    in_flight: Arc<AtomicBool>,
    result: Arc<Mutex<Vec<PassTime>>>,
    /// The pass names of the frames being timed, shared (not copied) with the readback
    /// callback; rebuilt only when the sequence of names changes.
    labels: Mutex<Arc<[Arc<str>]>>,
    period_ns: f32,
}

/// Two timestamps per pass: room for the layers demo's plans (a plan with more than 16
/// passes is not timed).
const MAX_QUERIES: u32 = 32;

impl GpuTimer {
    fn new(gpu: &Gpu) -> Self {
        let queries = gpu.timestamps.then(|| {
            gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("glass-preview timestamps"),
                ty: wgpu::QueryType::Timestamp,
                count: MAX_QUERIES,
            })
        });
        let size = u64::from(MAX_QUERIES) * 8;
        Self {
            queries,
            resolve: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("timestamp resolve"),
                size,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            readback: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("timestamp readback"),
                size,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            in_flight: Arc::new(AtomicBool::new(false)),
            result: Arc::new(Mutex::new(Vec::new())),
            labels: Mutex::new(Arc::from(Vec::new())),
            period_ns: gpu.queue.get_timestamp_period(),
        }
    }

    /// Timestamp writes for a frame of `passes` timed passes, unless the previous readback is
    /// still pending, the frame has no pass, or it has more passes than there are slots.
    pub fn begin(&self, passes: usize) -> Option<(&wgpu::QuerySet, u32)> {
        if passes == 0 || passes * 2 > MAX_QUERIES as usize || self.in_flight.load(Ordering::Acquire)
        {
            return None;
        }
        self.queries.as_ref().map(|q| (q, 0))
    }

    /// True while a timestamp readback has been started and its callback has not run yet. The
    /// callback runs when the device is polled.
    pub fn is_pending(&self) -> bool {
        self.in_flight.load(Ordering::Acquire)
    }

    /// The shared label list for `names`: the one from the last frame when the names are the
    /// same (the usual case: no allocation), a new one otherwise.
    fn labels_for(&self, names: &PassNames) -> Arc<[Arc<str>]> {
        let mut current = self.labels.lock().unwrap_or_else(|p| p.into_inner());
        let same = current.len() == names.len()
            && current.iter().zip(names.iter()).all(|(a, b)| &**a == b);
        if !same {
            *current = names.iter().map(Arc::from).collect();
        }
        current.clone()
    }

    /// After the passes: resolve and copy the timestamps of `passes` passes.
    pub fn resolve(&self, encoder: &mut wgpu::CommandEncoder, passes: usize) {
        let Some(queries) = &self.queries else {
            return;
        };
        let count = (passes as u32 * 2).min(MAX_QUERIES);
        encoder.resolve_query_set(queries, 0..count, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.readback, 0, u64::from(count) * 8);
    }

    /// After `submit`: start reading the copy back; the result shows up in `latest`.
    pub fn after_submit(&self, names: &PassNames) {
        // No pass, nothing to read (and an empty buffer slice must not be mapped).
        if self.queries.is_none() || names.is_empty() {
            return;
        }
        self.in_flight.store(true, Ordering::Release);
        let readback = self.readback.clone();
        let in_flight = self.in_flight.clone();
        let result = self.result.clone();
        let labels = self.labels_for(names);
        let period = f64::from(self.period_ns);
        let bytes = (labels.len() * 16) as u64;
        self.readback
            .slice(0..bytes)
            .map_async(wgpu::MapMode::Read, move |status| {
                if status.is_ok() {
                    if let Ok(view) = readback.slice(0..bytes).get_mapped_range() {
                        let mut times = result.lock().unwrap_or_else(|p| p.into_inner());
                        times.clear();
                        // Two 8-byte timestamps per pass: start, end.
                        for (name, pair) in labels.iter().zip(view.as_chunks::<16>().0.iter()) {
                            let (start, end) = pair.split_at(8);
                            let start = u64::from_le_bytes(start.try_into().unwrap_or([0; 8]));
                            let end = u64::from_le_bytes(end.try_into().unwrap_or([0; 8]));
                            let dt = end.saturating_sub(start);
                            times.push((name.clone(), dt as f64 * period / 1000.0));
                        }
                    }
                    readback.unmap();
                }
                in_flight.store(false, Ordering::Release);
            });
    }

    /// Per-pass GPU microseconds of the last timed frame.
    pub fn latest(&self) -> Vec<PassTime> {
        self.result
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(appearance: f32) -> Settings {
        let mut s = Settings::default();
        s.glass.appearance = appearance;
        s
    }

    #[test]
    fn stage_covers_margin_plus_blur_reach() {
        // The rule, derived from the library: margin plus blur reach, never under the minimum.
        for appearance in [0.0, 0.5, 1.0] {
            let s = at(appearance);
            let r = s.effective_glass().resolve();
            assert_eq!(
                stage_px(&s),
                MIN_STAGE_PX.max(r.margin + r.blur_reach_px()),
                "appearance {appearance}"
            );
        }
        // Today's numbers at 400x160 (decimation 8 with region rounding): reach 7 / 11 / 133 px,
        // margin 18 -> 25 / 29 / 151 px beyond the glass; the first two sit under the minimum.
        assert_eq!(stage_px(&at(0.0)), MIN_STAGE_PX);
        assert_eq!(stage_px(&at(0.5)), MIN_STAGE_PX);
        assert_eq!(at(1.0).effective_glass().resolve().blur_reach_px(), 133);
        assert_eq!(stage_px(&at(1.0)), 151);
        // Whatever the slider says, the frame holds the draw margin and the blur reach.
        for step in 0..=100 {
            let s = at(step as f32 / 100.0);
            let r = s.effective_glass().resolve();
            assert!(stage_px(&s) >= r.margin + r.blur_reach_px(), "step {step}");
        }
    }

    #[test]
    fn stage_follows_the_blur_switch_and_the_size() {
        let mut s = at(1.0);
        s.blur_enabled = false;
        assert_eq!(stage_px(&s), MIN_STAGE_PX);
        // A bigger glass blurs more at the same appearance, up to the kernel cap.
        let mut big = at(0.75);
        big.glass.size_px = [800.0, 320.0];
        assert!(stage_px(&big) > stage_px(&at(0.75)));
        // A big shadow margin alone can exceed the minimum.
        let mut shadow = at(0.0);
        shadow.glass.shadow_radius_rel = 0.3;
        assert_eq!(stage_px(&shadow), 52 + 7); // margin ceil(48 + 3.2), reach 7
    }

    #[test]
    fn window_is_glass_plus_two_stages() {
        let s = at(1.0);
        let stage = stage_px(&s);
        assert_eq!(window_size(&s), [400 + 2 * stage, 160 + 2 * stage]);
        // Today's concrete size at appearance 1 (stage 151 px).
        assert_eq!(window_size(&s), [702, 462]);
    }
}
