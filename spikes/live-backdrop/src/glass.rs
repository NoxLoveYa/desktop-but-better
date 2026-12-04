//! The glass window and what draws into it.
//!
//! * The window: borderless, topmost, `WS_EX_NOREDIRECTIONBITMAP`, never activated, with the
//!   size of the glass plus its draw margin (`layout::Layout::window`). It takes no input at
//!   all (`make_click_through`); an input-only window shaped like the glass does
//!   (`input_window.rs`, `hit_test.rs`), so clicks outside the glass shape fall through.
//! * The surface: wgpu's DX12 backend with `Dx12SwapchainKind::DxgiFromVisual` makes a
//!   DirectComposition swap chain with premultiplied alpha, so only the glass is drawn and
//!   the real desktop shows through everywhere else (as in glass-preview).
//! * The backdrop texture holds the source's region (the window grown by the blur reach),
//!   uploaded from a [`BackdropFrame`]; the window sits `reach` px inside it.
//! * Three looks: the real glass shader (`GlassRenderer` of glass-shader, Layer output),
//!   pass-through (backdrop 1:1, opaque, inside the shape) and solid magenta, both from
//!   `shaders/debug.wgsl`.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

use dbb_glass::{
    blur::BlurPipeline,
    glass::{GlassPipeline, GlassRenderer, OutputMode},
    gpu::{clamp_linear_sampler, fullscreen_pipeline, pass_bind_group_layout, Gpu, FORMAT},
    params::GlassParams,
};
use winit::{
    dpi::{PhysicalPosition, PhysicalSize},
    event_loop::ActiveEventLoop,
    platform::windows::WindowAttributesExtWindows,
    window::{Window, WindowLevel},
};

use crate::{
    layout::Layout,
    share::GpuHandles,
    source::{BackdropFrame, FrameData},
};

/// The backdrop texture format: captures are BGRA, the shaders sample it as RGBA.
const BACKDROP_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlassMode {
    /// The real glass shader.
    Shader,
    /// Backdrop 1:1, opaque, inside the shape (latency tests, fidelity).
    PassThrough,
    /// Solid magenta inside the shape (purity test).
    Magenta,
}

impl GlassMode {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::PassThrough,
            2 => Self::Magenta,
            _ => Self::Shader,
        }
    }

    pub fn to_u8(self) -> u8 {
        match self {
            Self::Shader => 0,
            Self::PassThrough => 1,
            Self::Magenta => 2,
        }
    }
}

/// The present mode of the glass. LB4 found that the swap chain's present queue, not the capture
/// path, was most of the end-to-end lag once the CPU readback was gone: with `Fifo` (what `AutoVsync`
/// picks, glass-preview's choice) every present waits for the previous one to be shown and
/// the lag is 3 to 4 frames at 280 Hz; with `Mailbox` (DXGI flip model, sync interval 0 without the
/// tearing flag: DWM shows the newest queued buffer, an older one is replaced) it is 1 to 2.
/// `Mailbox` is the default when the surface offers it; `LB_PRESENT=fifo|mailbox|immediate|auto`
/// overrides it (for the A/B numbers in the README).
fn present_mode_from_env(caps: &wgpu::SurfaceCapabilities) -> wgpu::PresentMode {
    let asked = match std::env::var("LB_PRESENT").as_deref() {
        Ok("fifo") => Some(wgpu::PresentMode::Fifo),
        Ok("mailbox") | Err(_) => Some(wgpu::PresentMode::Mailbox),
        Ok("immediate") => Some(wgpu::PresentMode::Immediate),
        Ok(_) => None,
    };
    match asked {
        Some(mode) if caps.present_modes.contains(&mode) => mode,
        Some(mode) => {
            println!(
                "present mode {mode:?} is not offered ({:?}), using AutoVsync",
                caps.present_modes
            );
            wgpu::PresentMode::AutoVsync
        }
        None => wgpu::PresentMode::AutoVsync,
    }
}

/// Creates the glass window, hidden, at its final rect.
pub fn create_window(el: &ActiveEventLoop, layout: &Layout) -> Result<Arc<Window>, String> {
    let w = &layout.window;
    let window = el
        .create_window(
            Window::default_attributes()
                .with_title("live-backdrop glass")
                .with_decorations(false)
                .with_transparent(true)
                .with_no_redirection_bitmap(true)
                .with_skip_taskbar(true)
                .with_resizable(false)
                .with_active(false)
                .with_window_level(WindowLevel::AlwaysOnTop)
                .with_inner_size(PhysicalSize::new(w.w, w.h))
                .with_position(PhysicalPosition::new(w.x, w.y))
                .with_visible(false),
        )
        .map_err(|e| format!("create glass window: {e}"))?;
    Ok(Arc::new(window))
}

/// Makes the visible glass window click-through everywhere (`WS_EX_LAYERED |
/// WS_EX_TRANSPARENT`, winit's `set_cursor_hittest(false)`); the input window
/// (`input_window.rs`) takes the clicks on the glass shape.
pub fn make_click_through(window: &Window) -> Result<(), String> {
    window
        .set_cursor_hittest(false)
        .map_err(|e| format!("set_cursor_hittest(false): {e}"))
}

/// How the glass reaches the screen, printed at start.
#[derive(Clone, Debug)]
pub struct PresentInfo {
    pub adapter: String,
    pub backend: String,
    pub alpha_mode: String,
    pub format: String,
    pub present_mode: String,
    pub timestamps: bool,
}

pub struct Gfx {
    pub gpu: Gpu,
    debug: DebugPipeline,
    timer: GpuTimer,
}

pub struct Glass {
    pub gfx: Gfx,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    layout: Layout,
    backdrop: wgpu::Texture,
    renderer: GlassRenderer,
    debug: DebugBinding,
    has_backdrop: bool,
    pub present: PresentInfo,
    /// GPU time per pass of the last timed frame, in microseconds.
    pub gpu_us: Arc<Mutex<Vec<(&'static str, f64)>>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderOutcome {
    Presented,
    /// Nothing to draw yet (no backdrop) or the surface was not ready.
    Skipped(&'static str),
}

impl Glass {
    pub fn new(window: Arc<Window>, layout: Layout, params: &GlassParams) -> Result<Self, String> {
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
            .create_surface(window.clone())
            .map_err(|e| format!("create glass surface: {e}"))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .map_err(|e| format!("no adapter: {e}"))?;
        let timestamps = adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("live-backdrop"),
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
        let size = window.inner_size();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: FORMAT,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: present_mode_from_env(&caps),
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

        let glass_pipe = GlassPipeline::new(&gpu.device, OutputMode::Layer);
        let blur = BlurPipeline::new(&gpu.device);
        let debug = DebugPipeline::new(&gpu.device);
        let timer = GpuTimer::new(&gpu);
        let gpu_us = timer.result.clone();

        let backdrop = gpu.backdrop_texture(
            "backdrop",
            layout.region.w,
            layout.region.h,
            BACKDROP_FORMAT,
        );
        let centre = [(layout.region.w / 2) as i32, (layout.region.h / 2) as i32];
        let renderer = GlassRenderer::with_pipelines(
            &gpu,
            &glass_pipe,
            Some(&blur),
            &backdrop,
            centre,
            params,
            None,
        );
        let debug_binding = DebugBinding::new(&gpu, &debug, &backdrop, &layout, params);
        Ok(Self {
            gfx: Gfx { gpu, debug, timer },
            surface,
            config,
            layout,
            backdrop,
            renderer,
            debug: debug_binding,
            has_backdrop: false,
            present,
            gpu_us,
        })
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    pub fn has_backdrop(&self) -> bool {
        self.has_backdrop
    }

    /// The device a GPU-path source imports its textures into.
    pub fn gpu_handles(&self) -> GpuHandles {
        GpuHandles {
            device: self.gfx.gpu.device.clone(),
        }
    }

    /// Makes a source frame the backdrop. False when its region is not the one the glass was
    /// built for. A CPU frame is uploaded (`write_texture`); a GPU frame is one region-sized
    /// GPU copy from its shared slot, ordered by the fences of `share.rs`.
    pub fn upload(&mut self, frame: &mut BackdropFrame) -> bool {
        if frame.region != self.layout.region {
            return false;
        }
        let (w, h) = (frame.region.w, frame.region.h);
        match &mut frame.data {
            FrameData::Cpu(bgra) => {
                self.gfx.gpu.queue.write_texture(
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
            }
            FrameData::Gpu(gpu) => {
                let queue = &self.gfx.gpu.queue;
                // Order of the staged fences: the next submit waits for the capture device's copy,
                // runs the copy below, then signals that the slot may be reused.
                if let Err(e) = gpu.wait_for_capture(queue) {
                    println!("GPU frame skipped: {e}");
                    return false;
                }
                let mut encoder =
                    self.gfx
                        .gpu
                        .device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("backdrop copy"),
                        });
                encoder.copy_texture_to_texture(
                    gpu.texture().as_image_copy(),
                    self.backdrop.as_image_copy(),
                    wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                );
                if let Err(e) = gpu.done_reading(queue) {
                    println!("GPU frame skipped: {e}");
                    return false;
                }
                queue.submit([encoder.finish()]);
            }
        }
        self.has_backdrop = true;
        true
    }

    /// The backdrop texture as BGRA bytes (tests: blocks until the GPU is done).
    pub fn read_backdrop(&self) -> Vec<u8> {
        self.gfx.gpu.read_rgba8(&self.backdrop)
    }

    /// Draws one frame in `mode` and presents it.
    pub fn render(&mut self, mode: GlassMode) -> RenderOutcome {
        if !self.has_backdrop {
            return RenderOutcome::Skipped("no backdrop yet");
        }
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.gfx.gpu.device, &self.config);
                return RenderOutcome::Skipped("surface outdated");
            }
            _ => return RenderOutcome::Skipped("surface not ready"),
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let names: Vec<&'static str> = match mode {
            GlassMode::Shader if self.renderer.blur.is_some() => {
                vec!["blur H", "blur V", "glass"]
            }
            GlassMode::Shader => vec!["glass"],
            _ => vec!["debug"],
        };
        let timer = &self.gfx.timer;
        let ts = timer.begin();
        let mut encoder = self
            .gfx
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        match mode {
            GlassMode::Shader => self.renderer.encode(&mut encoder, &view, ts),
            GlassMode::PassThrough | GlassMode::Magenta => {
                self.gfx.debug.encode(&mut encoder, &view, &self.debug, mode, ts);
            }
        }
        if ts.is_some() {
            timer.resolve(&mut encoder, names.len());
        }
        self.gfx.gpu.queue.submit([encoder.finish()]);
        self.gfx.gpu.queue.present(frame);
        if ts.is_some() {
            timer.after_submit(names);
        }
        let _ = self.gfx.gpu.device.poll(wgpu::PollType::Poll);
        RenderOutcome::Presented
    }

    pub fn gpu_errors(&self) -> usize {
        self.gfx.gpu.error_count()
    }
}

// ---------------------------------------------------------------------------------------
// Pass-through / magenta pass
// ---------------------------------------------------------------------------------------

struct DebugPipeline {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
}

impl DebugPipeline {
    fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("debug"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/debug.wgsl").into()),
        });
        let layout = pass_bind_group_layout(device, "debug layout");
        let pipeline = fullscreen_pipeline(device, "debug", &module, &layout, None);
        Self {
            pipeline,
            layout,
            sampler: clamp_linear_sampler(device),
        }
    }

    fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        binding: &DebugBinding,
        mode: GlassMode,
        ts: Option<(&wgpu::QuerySet, u32)>,
    ) {
        binding.set_mode(mode);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("debug"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: dbb_glass::gpu::timestamp_writes(ts, 0),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &binding.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

struct DebugBinding {
    bind_group: wgpu::BindGroup,
    uniforms: wgpu::Buffer,
    queue: wgpu::Queue,
    window_and_shape: [f32; 8],
    last_mode: std::cell::Cell<Option<GlassMode>>,
}

impl DebugBinding {
    fn new(
        gpu: &Gpu,
        pipeline: &DebugPipeline,
        backdrop: &wgpu::Texture,
        layout: &Layout,
        params: &GlassParams,
    ) -> Self {
        let uniforms = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("debug uniforms"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let view = backdrop.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("debug"),
            layout: &pipeline.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&pipeline.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
            ],
        });
        Self {
            bind_group,
            uniforms,
            queue: gpu.queue.clone(),
            window_and_shape: [
                layout.reach as f32,
                layout.reach as f32,
                layout.window.w as f32,
                layout.window.h as f32,
                params.size_px[0] / 2.0,
                params.size_px[1] / 2.0,
                params.corner_radius_px,
                0.0,
            ],
            last_mode: std::cell::Cell::new(None),
        }
    }

    /// One 32-byte uniform write, only when the mode changed.
    fn set_mode(&self, mode: GlassMode) {
        if self.last_mode.get() == Some(mode) {
            return;
        }
        let mut data = self.window_and_shape;
        data[7] = if mode == GlassMode::Magenta { 1.0 } else { 0.0 };
        let mut bytes = [0u8; 32];
        for (chunk, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(data) {
            chunk.copy_from_slice(&value.to_le_bytes());
        }
        self.queue.write_buffer(&self.uniforms, 0, &bytes);
        self.last_mode.set(Some(mode));
    }
}

// ---------------------------------------------------------------------------------------
// GPU timing (timestamp queries, read back one frame late without stalling)
// ---------------------------------------------------------------------------------------

struct GpuTimer {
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
                label: Some("live-backdrop timestamps"),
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
    fn begin(&self) -> Option<(&wgpu::QuerySet, u32)> {
        if self.in_flight.load(Ordering::Acquire) {
            return None;
        }
        self.queries.as_ref().map(|q| (q, 0))
    }

    fn resolve(&self, encoder: &mut wgpu::CommandEncoder, passes: usize) {
        let Some(queries) = &self.queries else {
            return;
        };
        let count = (passes as u32 * 2).min(MAX_QUERIES);
        encoder.resolve_query_set(queries, 0..count, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.readback, 0, u64::from(count) * 8);
    }

    fn after_submit(&self, names: Vec<&'static str>) {
        if self.queries.is_none() {
            return;
        }
        self.in_flight.store(true, Ordering::Release);
        let readback = self.readback.clone();
        let in_flight = self.in_flight.clone();
        let result = self.result.clone();
        let period = f64::from(self.period_ns);
        let bytes = (names.len().min(MAX_QUERIES as usize / 2) * 16) as u64;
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
                            .filter(|(i, _)| i * 2 + 1 < ticks.len())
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
}
