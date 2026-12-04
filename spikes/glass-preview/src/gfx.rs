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
    reference::{ReferenceLayer, ReferenceLayerPipeline, ReferencePipeline, ReferenceRenderer},
};
use winit::window::Window;

use crate::settings::Settings;

/// Transparent frame between the glass and the window edge. It holds the draw margin and
/// the pixels the blur reads beyond the draw rect (kernel radius up to 32 px, margin up
/// to 16), so the backdrop texture can be the window rect itself: the window pixels and
/// the captured pixels line up 1:1 and the shader needs no extra offsets.
pub const STAGE_PX: u32 = 48;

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

/// Per-size resources: the backdrop texture (the captured window rect), the reworked glass
/// renderer and the reference renderer with its layer adapter. All are kept in step with
/// the settings; the active one is chosen at draw time.
pub struct Scene {
    pub size: [u32; 2],
    pub backdrop: wgpu::Texture,
    /// Which backdrop (`Running::backdrop_gen`) the texture holds; 0 = none or a test card.
    /// Only the per-frame log reads it.
    pub gen: u64,
    glass: GlassRenderer,
    reference: ReferenceRenderer,
    reference_layer: ReferenceLayer,
    has_backdrop: bool,
}

impl Scene {
    pub fn new(gfx: &Gfx, size: [u32; 2], settings: &Settings) -> Self {
        let gpu = &gfx.gpu;
        let backdrop = gpu.backdrop_texture("backdrop", size[0], size[1], BACKDROP_FORMAT);
        let centre = [(size[0] / 2) as i32, (size[1] / 2) as i32];
        let glass = Self::build_glass(gfx, &backdrop, centre, settings);
        let (reference, reference_layer) = Self::build_reference(gfx, &backdrop, centre, settings);
        Self {
            size,
            backdrop,
            gen: 0,
            glass,
            reference,
            reference_layer,
            has_backdrop: false,
        }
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

    /// Names of the timed passes of the active look, in slot order.
    pub fn pass_names(&self, settings: &Settings) -> Vec<&'static str> {
        if settings.use_reference {
            vec!["reference", "layer"]
        } else if self.glass.blur.is_some() {
            vec!["blur H", "blur V", "glass"]
        } else {
            vec!["glass"]
        }
    }

    /// Records the whole bubble: clear (transparent, or the test card), then the active look.
    /// The target must be `size` pixels and `Rgba8Unorm`.
    pub fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        settings: &Settings,
        ts: Option<(&wgpu::QuerySet, u32)>,
    ) {
        let clear = match settings.card.clear_rgb() {
            Some([r, g, b]) => wgpu::Color {
                r: f64::from(r),
                g: f64::from(g),
                b: f64::from(b),
                a: 1.0,
            },
            None => wgpu::Color::TRANSPARENT,
        };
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

/// Renders the scene into a fresh offscreen texture and reads it back: premultiplied RGBA8,
/// window-sized. The same passes as the screen, so it shows what the screen shows.
pub fn render_offscreen(gfx: &Gfx, scene: &Scene, settings: &Settings) -> Vec<u8> {
    let target = gfx.gpu.target("offscreen", scene.size[0], scene.size[1]);
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let mut encoder = gfx
        .gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    scene.encode(&mut encoder, &view, settings, None);
    gfx.gpu.queue.submit([encoder.finish()]);
    gfx.gpu.read_rgba8(&target)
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

/// GPU time per pass from timestamp queries, read back one frame late without stalling:
/// while a readback is in flight the next frame just skips timing.
pub struct GpuTimer {
    queries: Option<wgpu::QuerySet>,
    resolve: wgpu::Buffer,
    readback: wgpu::Buffer,
    in_flight: Arc<AtomicBool>,
    result: Arc<Mutex<Vec<(&'static str, f64)>>>,
    period_ns: f32,
}

const MAX_QUERIES: u32 = 6;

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
            period_ns: gpu.queue.get_timestamp_period(),
        }
    }

    /// Timestamp writes for this frame, unless the previous readback is still pending.
    pub fn begin(&self) -> Option<(&wgpu::QuerySet, u32)> {
        if self.in_flight.load(Ordering::Acquire) {
            return None;
        }
        self.queries.as_ref().map(|q| (q, 0))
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
    pub fn after_submit(&self, names: Vec<&'static str>) {
        if self.queries.is_none() {
            return;
        }
        self.in_flight.store(true, Ordering::Release);
        let readback = self.readback.clone();
        let in_flight = self.in_flight.clone();
        let result = self.result.clone();
        let period = f64::from(self.period_ns);
        let bytes = (names.len() * 16) as u64;
        self.readback
            .slice(0..bytes)
            .map_async(wgpu::MapMode::Read, move |status| {
                if status.is_ok() {
                    if let Ok(view) = readback.slice(0..bytes).get_mapped_range() {
                        let ticks: Vec<u64> = view
                            .as_chunks::<8>()
                            .0
                            .iter()
                            .map(|c| u64::from_le_bytes(*c))
                            .collect();
                        let times = names
                            .iter()
                            .enumerate()
                            .map(|(i, name)| {
                                let dt = ticks[i * 2 + 1].saturating_sub(ticks[i * 2]);
                                (*name, dt as f64 * period / 1000.0)
                            })
                            .collect();
                        *result.lock().unwrap_or_else(|p| p.into_inner()) = times;
                    }
                    readback.unmap();
                }
                in_flight.store(false, Ordering::Release);
            });
    }

    /// Per-pass GPU microseconds of the last timed frame.
    pub fn latest(&self) -> Vec<(&'static str, f64)> {
        self.result
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}
