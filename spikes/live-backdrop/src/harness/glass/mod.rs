//! The glass window and what draws into it.
//!
//! * The window: borderless, topmost, `WS_EX_NOREDIRECTIONBITMAP`, never activated, with the
//!   size of the glass plus its draw margin (`layout::Layout::window`). It takes no input at
//!   all (`make_click_through`); an input-only window shaped like the glass does
//!   (`input_window.rs`, `dbb_win::hit_test`), so clicks outside the glass shape fall through.
//! * The surface: `dbb_win::surface::LayerDevice`, a DirectComposition swap chain with
//!   premultiplied alpha, so only the glass is drawn and the real desktop shows through
//!   everywhere else (as in glass-preview). `Mailbox` presents when the surface offers it.
//! * The backdrop texture holds the source's region (the window grown by the blur reach),
//!   uploaded from a [`BackdropFrame`]; the window sits `reach` px inside it.
//! * Three looks: the real glass shader (`GlassRenderer`, Layer output), pass-through (backdrop
//!   1:1, opaque, inside the shape) and solid magenta, both from `shaders/debug.wgsl`
//!   ([`debug`]).

mod debug;

use std::sync::Arc;

use dbb_glass::{
    BlurPipeline, GlassParams, GlassPipeline, GlassRenderer, Gpu, OutputMode, PassTimer,
};
use dbb_win::{
    backdrop::{BackdropFrame, FrameData, GpuFrame, GpuHandles},
    surface::{LayerDevice, PresentChoice, PresentRequest, WindowSurface},
};
use winit::{
    dpi::{PhysicalPosition, PhysicalSize},
    event_loop::ActiveEventLoop,
    platform::windows::WindowAttributesExtWindows,
    window::{Window, WindowLevel},
};

use super::layout::Layout;
use debug::{DebugBinding, DebugPipeline};

/// The backdrop texture format: captures are BGRA, the shaders sample it as RGBA.
const BACKDROP_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

/// What the glass draws.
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

/// The GPU side of the harness: the device, the debug look and the pass timer.
pub struct Gfx {
    pub gpu: Gpu,
    debug: DebugPipeline,
    timer: Arc<PassTimer>,
}

pub struct Glass {
    pub gfx: Gfx,
    surface: WindowSurface,
    layout: Layout,
    backdrop: wgpu::Texture,
    renderer: GlassRenderer,
    debug: DebugBinding,
    has_backdrop: bool,
    /// The newest GPU frame, copied into ackdrop inside the next frame's submit (one GPU submit per frame).
    pending: Option<GpuFrame>,
    pub present: PresentInfo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderOutcome {
    Presented,
    /// Nothing to draw yet (no backdrop) or the surface was not ready.
    Skipped(&'static str),
}

impl Glass {
    /// The glass of `window`. `request`: how the swap chain presents (LB4: `Mailbox` is 1 to 2
    /// frames of lag at 280 Hz, vsynced presents 3 to 4).
    pub fn new(
        window: Arc<Window>,
        layout: Layout,
        params: &GlassParams,
        request: PresentRequest,
    ) -> Result<Self, String> {
        let size = window.inner_size();
        let (device, surface, choice) =
            LayerDevice::with_present(window, [size.width, size.height], "live-backdrop", request)?;
        let LayerDevice { adapter, gpu, .. } = device;
        let info = adapter.get_info();
        let present = present_info(&info, &surface, &choice, gpu.timestamps);

        let glass_pipe = GlassPipeline::new(&gpu.device, OutputMode::Layer);
        let blur = BlurPipeline::new(&gpu.device);
        let debug = DebugPipeline::new(&gpu.device);
        let timer = Arc::new(PassTimer::new(&gpu, "live-backdrop timestamps"));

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
            layout,
            backdrop,
            renderer,
            debug: debug_binding,
            has_backdrop: false,
            pending: None,
            present,
        })
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    pub fn has_backdrop(&self) -> bool {
        self.has_backdrop
    }

    /// The pass timer: GPU time per pass of the last timed frame, one frame late.
    pub fn timer(&self) -> Arc<PassTimer> {
        self.gfx.timer.clone()
    }

    /// The device a GPU-path source imports its textures into.
    pub fn gpu_handles(&self) -> GpuHandles {
        GpuHandles {
            device: self.gfx.gpu.device.clone(),
            token: None,
        }
    }

    /// Makes a source frame the backdrop. False when its region is not the one the glass was
    /// built for. A CPU frame is uploaded (`write_texture`); a GPU frame is one region-sized
    /// GPU copy from its shared slot, ordered by the ring's fences, recorded into the next
    /// `render` (a newer frame replaces it before that).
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
                self.pending = None;
            }
            // Taken out of the frame: the next render copies it, in its own submit. Whoever reads the frame afterwards
            // (`take_frame`) knows it was a GPU one.
            FrameData::Gpu(_) => {
                if let FrameData::Gpu(gpu) = std::mem::replace(&mut frame.data, FrameData::Cpu(Vec::new())) {
                    self.pending = Some(gpu);
                }
            }
        }
        self.has_backdrop = true;
        true
    }

    /// The backdrop texture as BGRA bytes (tests: blocks until the GPU is done).
    pub fn read_backdrop(&mut self) -> Vec<u8> {
        let mut encoder = self
            .gfx
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("backdrop copy") });
        let held = self.record_pending(&mut encoder);
        self.gfx.gpu.queue.submit([encoder.finish()]);
        drop(held);
        self.gfx.gpu.read_rgba8(&self.backdrop)
    }

    /// Records the copy of the pending GPU frame into `encoder`, whose submit must come next. The
    /// frame goes back to the ring when it is dropped after that submit.
    fn record_pending(&mut self, encoder: &mut wgpu::CommandEncoder) -> Option<GpuFrame> {
        let mut gpu = self.pending.take()?;
        let (w, h) = (self.layout.region.w, self.layout.region.h);
        let extent = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
        match gpu.copy_to(&self.gfx.gpu.queue, encoder, self.backdrop.as_image_copy(), extent) {
            Ok(()) => Some(gpu),
            Err(e) => {
                println!("GPU frame skipped: {e}");
                None
            }
        }
    }

    /// Draws one frame in `mode` and presents it.
    pub fn render(&mut self, mode: GlassMode) -> RenderOutcome {
        if !self.has_backdrop {
            return RenderOutcome::Skipped("no backdrop yet");
        }
        let frame = match self.surface.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.reconfigure(&self.gfx.gpu.device);
                return RenderOutcome::Skipped("surface outdated");
            }
            _ => return RenderOutcome::Skipped("surface not ready"),
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let names: &[&str] = match mode {
            GlassMode::Shader if self.renderer.blur.is_some() => &["blur H", "blur V", "glass"],
            GlassMode::Shader => &["glass"],
            _ => &["debug"],
        };
        let timer = self.gfx.timer.clone();
        let ts = timer.begin(names.len());
        let mut encoder = self
            .gfx
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let held = self.record_pending(&mut encoder);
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
        drop(held);
        self.gfx.gpu.queue.present(frame);
        if ts.is_some() {
            timer.after_submit(names.iter().copied());
        }
        let _ = self.gfx.gpu.device.poll(wgpu::PollType::Poll);
        RenderOutcome::Presented
    }

    pub fn gpu_errors(&self) -> usize {
        self.gfx.gpu.error_count()
    }
}

fn present_info(
    info: &wgpu::AdapterInfo,
    surface: &WindowSurface,
    choice: &PresentChoice,
    timestamps: bool,
) -> PresentInfo {
    PresentInfo {
        adapter: info.name.clone(),
        backend: format!("{:?}", info.backend),
        alpha_mode: format!("{:?}", surface.config.alpha_mode),
        format: format!("{:?}", surface.config.format),
        present_mode: format!(
            "{:?}{}",
            surface.config.present_mode,
            if choice.fell_back() { " (Mailbox was not offered)" } else { "" }
        ),
        timestamps,
    }
}
