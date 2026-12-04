//! The bar window and its two composition trees (docs/shell-design.md 5.1, option R1):
//!
//! * a Windows.UI.Composition `DesktopWindowTarget` (non-topmost) holding the DWM glass, a
//!   sprite painted by the host backdrop brush, optionally through an effect graph, with a
//!   rounded clip and an optional tint sprite;
//! * a DirectComposition target (topmost) whose visual hosts a wgpu swap chain drawn by one
//!   `dbb_glass::Scene` (two quads).
//!
//! Everything runs on the UI thread that owns the window.

use dbb_glass::{
    wgpu, Fill, Gpu, ItemId, ItemKind, LayerPipelines, Quad, RectF, Scene, SceneOutput, FORMAT,
};
use windows::{
    core::{Interface, BOOL, PCWSTR},
    System::DispatcherQueueController,
    UI::{
        Color,
        Composition::{
            CompositionBrush, CompositionClip, CompositionGeometry,
            CompositionRoundedRectangleGeometry, Compositor, ContainerVisual, SpriteVisual, Visual,
        },
        Composition::Desktop::DesktopWindowTarget,
    },
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        Graphics::{
            DirectComposition::{
                DCompositionCreateDevice2, IDCompositionDevice, IDCompositionTarget,
                IDCompositionVisual,
            },
            Dwm::DwmSetWindowAttribute,
        },
        System::{
            LibraryLoader::GetModuleHandleW,
            WinRT::{
                Composition::ICompositorDesktopInterop, CreateDispatcherQueueController,
                DispatcherQueueOptions, RoInitialize, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT,
                RO_INIT_SINGLETHREADED,
            },
        },
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, LoadCursorW, RegisterClassExW,
            SetLayeredWindowAttributes, ShowWindow, IDC_ARROW, LWA_ALPHA, SW_SHOWNOACTIVATE,
            WM_ERASEBKGND, WM_MOUSEACTIVATE, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
            WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
            WS_POPUP,
        },
    },
};

use windows_numerics::{Vector2, Vector3};

use crate::effect;

/// `DWMWA_USE_HOSTBACKDROPBRUSH` (build 22000+).
const DWMWA_USE_HOSTBACKDROPBRUSH: i32 = 17;
const SOURCE: &str = "backdrop";

/// What the glass sprite is painted with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Glass {
    /// The host backdrop brush as it is: DWM's own blur floor.
    Plain,
    /// Gaussian blur of `sigma` px over the host backdrop.
    Blur(f32),
    /// Blur, then the veil `(1 - a) * B + a * slope * luma(B) + a * base` (one colour matrix).
    Veil { sigma: f32, a: f32, slope: f32, base: f32 },
    /// No backdrop at all: a colour brush (the "transparency effects off" fallback).
    Color([f32; 4]),
}

/// Which target is created first on the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    WinCompFirst,
    DCompFirst,
}

/// How the bar is made.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub glass: Glass,
    /// A colour sprite over the glass (straight RGBA); `None` for no tint.
    pub tint: Option<[f32; 4]>,
    pub order: Order,
    /// `WS_EX_LAYERED | WS_EX_TRANSPARENT` with alpha 255.
    pub layered: bool,
    /// Commit the DirectComposition device after the surface was configured (wgpu does not).
    pub commit: bool,
    /// Window rectangle on the virtual desktop, physical px.
    pub rect: [i32; 4],
    pub margin: i32,
    pub radius: f32,
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(3), // MA_NOACTIVATE
        WM_ERASEBKGND => LRESULT(1),
        // SAFETY: forwarding the message this procedure was called with.
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The window: no redirection bitmap, tool window, topmost, never activated.
pub fn create_window(opts: &Options) -> Result<HWND, String> {
    // SAFETY: plain calls; the strings live for the calls.
    unsafe {
        let instance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let class_name = wide("shell-host-bar");
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let mut ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
        if opts.layered {
            ex |= WS_EX_LAYERED | WS_EX_TRANSPARENT;
        }
        let [x, y, w, h] = opts.rect;
        let title = wide("shell-host bar");
        let hwnd = CreateWindowExW(
            ex,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            x,
            y,
            w,
            h,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| format!("CreateWindowExW: {e}"))?;
        if opts.layered {
            SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA)
                .map_err(|e| format!("SetLayeredWindowAttributes: {e}"))?;
        }
        let on = BOOL(1);
        DwmSetWindowAttribute(
            hwnd,
            windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(DWMWA_USE_HOSTBACKDROPBRUSH),
            &on as *const BOOL as *const _,
            std::mem::size_of::<BOOL>() as u32,
        )
        .map_err(|e| format!("DwmSetWindowAttribute(USE_HOSTBACKDROPBRUSH): {e}"))?;
        Ok(hwnd)
    }
}

/// The Windows.UI.Composition side of the bar.
pub struct WinComp {
    _queue: DispatcherQueueController,
    pub compositor: Compositor,
    _target: DesktopWindowTarget,
    _root: ContainerVisual,
    pub glass: SpriteVisual,
    pub tint: SpriteVisual,
    /// The rounded-rect geometry of the clip shared by `glass` and `tint` (local to the sprite).
    pub geometry: CompositionRoundedRectangleGeometry,
    backdrop: CompositionBrush,
}

fn vec2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

fn color(c: [f32; 4]) -> Color {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color { A: b(c[3]), R: b(c[0]), G: b(c[1]), B: b(c[2]) }
}

impl WinComp {
    pub fn new(hwnd: HWND, opts: &Options) -> Result<Self, String> {
        let e = |what: &'static str| move |err: windows::core::Error| format!("{what}: {err}");
        // SAFETY: plain calls on this (UI) thread.
        unsafe {
            // Already initialised (S_FALSE) or a different mode is fine for this spike.
            let _ = RoInitialize(RO_INIT_SINGLETHREADED);
        }
        let queue = unsafe {
            CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_NONE,
            })
        }
        .map_err(e("CreateDispatcherQueueController"))?;
        let compositor = Compositor::new().map_err(e("Compositor::new"))?;
        let interop: ICompositorDesktopInterop = compositor.cast().map_err(e("ICompositorDesktopInterop"))?;
        // SAFETY: `hwnd` is a live window of this thread.
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, false) }
            .map_err(e("CreateDesktopWindowTarget(non-topmost)"))?;
        let root = compositor.CreateContainerVisual().map_err(e("CreateContainerVisual"))?;
        let [_, _, w, h] = opts.rect;
        root.SetSize(vec2(w as f32, h as f32)).map_err(e("root.SetSize"))?;
        let root_visual: Visual = root.cast().map_err(e("root as Visual"))?;
        target.SetRoot(&root_visual).map_err(e("SetRoot"))?;

        let (gw, gh) = ((w - 2 * opts.margin) as f32, (h - 2 * opts.margin) as f32);
        let glass = compositor.CreateSpriteVisual().map_err(e("CreateSpriteVisual"))?;
        glass.SetSize(vec2(gw, gh)).map_err(e("glass.SetSize"))?;
        glass
            .SetOffset(Vector3 { X: opts.margin as f32, Y: opts.margin as f32, Z: 0.0 })
            .map_err(e("glass.SetOffset"))?;
        let geometry = compositor.CreateRoundedRectangleGeometry().map_err(e("CreateRoundedRectangleGeometry"))?;
        geometry.SetSize(vec2(gw, gh)).map_err(e("geometry.SetSize"))?;
        geometry.SetCornerRadius(vec2(opts.radius, opts.radius)).map_err(e("SetCornerRadius"))?;
        let rounded = geometry.clone();
        let geometry: CompositionGeometry = geometry.cast().map_err(e("geometry cast"))?;
        let clip = compositor.CreateGeometricClipWithGeometry(&geometry).map_err(e("CreateGeometricClip"))?;
        let clip: CompositionClip = clip.cast().map_err(e("clip cast"))?;
        glass.SetClip(&clip).map_err(e("glass.SetClip"))?;

        let tint = compositor.CreateSpriteVisual().map_err(e("CreateSpriteVisual (tint)"))?;
        tint.SetSize(vec2(gw, gh)).map_err(e("tint.SetSize"))?;
        tint.SetOffset(Vector3 { X: opts.margin as f32, Y: opts.margin as f32, Z: 0.0 })
            .map_err(e("tint.SetOffset"))?;
        tint.SetClip(&clip).map_err(e("tint.SetClip"))?;

        let children = root.Children().map_err(e("Children"))?;
        let glass_visual: Visual = glass.cast().map_err(e("glass as Visual"))?;
        let tint_visual: Visual = tint.cast().map_err(e("tint as Visual"))?;
        children.InsertAtTop(&glass_visual).map_err(e("InsertAtTop(glass)"))?;
        children.InsertAtTop(&tint_visual).map_err(e("InsertAtTop(tint)"))?;

        let backdrop: CompositionBrush = compositor
            .CreateHostBackdropBrush()
            .map_err(e("CreateHostBackdropBrush"))?
            .cast()
            .map_err(e("backdrop cast"))?;
        let mut me = Self {
            _queue: queue,
            compositor,
            _target: target,
            _root: root,
            glass,
            tint,
            geometry: rounded,
            backdrop,
        };
        me.set_glass(opts.glass)?;
        me.set_tint(opts.tint)?;
        Ok(me)
    }

    /// Paints the glass sprite.
    pub fn set_glass(&mut self, glass: Glass) -> Result<(), String> {
        let e = |what: &'static str| move |err: windows::core::Error| format!("{what}: {err}");
        let brush: CompositionBrush = match glass {
            Glass::Plain => self.backdrop.clone(),
            Glass::Blur(sigma) => {
                let graph = effect::blur_graph(SOURCE, sigma).map_err(e("blur graph"))?;
                effect::effect_brush(&self.compositor, &graph, SOURCE, &self.backdrop)
                    .map_err(e("blur effect brush"))?
                    .cast()
                    .map_err(e("effect brush cast"))?
            }
            Glass::Veil { sigma, a, slope, base } => {
                let graph = effect::blur_veil_graph(SOURCE, sigma, a, slope, base).map_err(e("veil graph"))?;
                effect::effect_brush(&self.compositor, &graph, SOURCE, &self.backdrop)
                    .map_err(e("veil effect brush"))?
                    .cast()
                    .map_err(e("effect brush cast"))?
            }
            Glass::Color(c) => self
                .compositor
                .CreateColorBrushWithColor(color(c))
                .map_err(e("CreateColorBrushWithColor"))?
                .cast()
                .map_err(e("color brush cast"))?,
        };
        self.glass.SetBrush(&brush).map_err(e("glass.SetBrush"))
    }

    /// The tint sprite: a colour brush (straight RGBA), or nothing.
    pub fn set_tint(&mut self, tint: Option<[f32; 4]>) -> Result<(), String> {
        let e = |what: &'static str| move |err: windows::core::Error| format!("{what}: {err}");
        match tint {
            Some(c) => {
                let brush = self.compositor.CreateColorBrushWithColor(color(c)).map_err(e("tint brush"))?;
                self.tint.SetBrush(&brush).map_err(e("tint.SetBrush"))?;
                self.tint.SetIsVisible(true).map_err(e("tint visible"))
            }
            None => self.tint.SetIsVisible(false).map_err(e("tint hidden")),
        }
    }

    pub fn set_glass_visible(&self, visible: bool) -> Result<(), String> {
        self.glass.SetIsVisible(visible).map_err(|e| format!("glass visibility: {e}"))
    }

    /// Moves and sizes the glass and tint sprites and their shared clip to `(x, y, w, h)` in
    /// window px (magnification: one call per frame).
    pub fn set_glass_rect(&self, x: f32, y: f32, w: f32, h: f32) -> Result<(), String> {
        let e = |what: &'static str| move |err: windows::core::Error| format!("{what}: {err}");
        let (size, offset) = (vec2(w, h), Vector3 { X: x, Y: y, Z: 0.0 });
        self.glass.SetSize(size).map_err(e("glass.SetSize"))?;
        self.glass.SetOffset(offset).map_err(e("glass.SetOffset"))?;
        self.tint.SetSize(size).map_err(e("tint.SetSize"))?;
        self.tint.SetOffset(offset).map_err(e("tint.SetOffset"))?;
        self.geometry.SetSize(size).map_err(e("geometry.SetSize"))
    }

    /// Approach 4: the sprites stay where `set_glass_rect` put them; only the shared clip moves
    /// and grows. `x` is relative to the sprite.
    pub fn set_clip_rect(&self, x: f32, w: f32, h: f32) -> Result<(), String> {
        let e = |what: &'static str| move |err: windows::core::Error| format!("{what}: {err}");
        self.geometry.SetOffset(vec2(x, 0.0)).map_err(e("geometry.SetOffset"))?;
        self.geometry.SetSize(vec2(w, h)).map_err(e("geometry.SetSize"))
    }

    /// Asks the compositor to send what is pending now instead of at the end of the dispatcher
    /// turn. The returned action is dropped.
    pub fn commit(&self) -> Result<(), String> {
        self.compositor.RequestCommitAsync().map(|_| ()).map_err(|e| format!("RequestCommitAsync: {e}"))
    }
}

/// The DirectComposition side: one device, one topmost target, one visual.
pub struct DComp {
    pub device: IDCompositionDevice,
    _target: IDCompositionTarget,
    pub visual: IDCompositionVisual,
}

impl DComp {
    pub fn new(hwnd: HWND) -> Result<Self, String> {
        let e = |what: &'static str| move |err: windows::core::Error| format!("{what}: {err}");
        // SAFETY: plain calls; `hwnd` is a live window of this thread.
        unsafe {
            let device: IDCompositionDevice =
                DCompositionCreateDevice2(None).map_err(e("DCompositionCreateDevice2"))?;
            let target = device
                .CreateTargetForHwnd(hwnd, true)
                .map_err(e("CreateTargetForHwnd(topmost)"))?;
            let visual = device.CreateVisual().map_err(e("CreateVisual"))?;
            target.SetRoot(&visual).map_err(e("target.SetRoot"))?;
            device.Commit().map_err(e("Commit"))?;
            Ok(Self { device, _target: target, visual })
        }
    }
}

/// The wgpu side: device, a surface made from the DComp visual, and the scene.
pub struct Content {
    pub gpu: Gpu,
    pub adapter_name: String,
    pub surface: wgpu::Surface<'static>,
    pub config: wgpu::SurfaceConfiguration,
    pub scene: Scene,
    pub frames: u32,
    /// The two demo quads of S1a (the magnify rig removes them).
    pub quad_ids: Vec<ItemId>,
    _pipelines: LayerPipelines,
    _dummy: wgpu::Texture,
}

impl Content {
    pub fn new(dcomp: &DComp, size: [u32; 2], commit: bool) -> Result<Self, String> {
        let mut options = wgpu::BackendOptions::from_env_or_default();
        options.dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            backend_options: options,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        // SAFETY: the visual is a live IDCompositionVisual; wgpu keeps its own reference.
        let surface = unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CompositionVisual(
                dcomp.visual.as_raw(),
            ))
        }
        .map_err(|e| format!("create_surface_unsafe(CompositionVisual): {e}"))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .map_err(|e| format!("no adapter: {e}"))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("shell-host"),
            ..Default::default()
        }))
        .map_err(|e| format!("no device: {e}"))?;
        let info = adapter.get_info();
        let adapter_name = format!("{} ({:?})", info.name, info.backend);
        let gpu = Gpu::from_parts(device, queue, info, false);
        let caps = surface.get_capabilities(&adapter);
        if !caps.formats.contains(&FORMAT) {
            return Err(format!("surface formats {:?} lack {FORMAT:?}", caps.formats));
        }
        if !caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::PreMultiplied) {
            return Err(format!("surface alpha modes {:?} lack PreMultiplied", caps.alpha_modes));
        }
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: FORMAT,
            width: size[0],
            height: size[1],
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 1,
            alpha_mode: wgpu::CompositeAlphaMode::PreMultiplied,
            view_formats: vec![],
            color_space: wgpu::SurfaceColorSpace::Srgb,
        };
        surface.configure(&gpu.device, &config);
        // wgpu's visual target calls SetContent but never Commit.
        if commit {
            // SAFETY: plain call on the live device.
            unsafe { dcomp.device.Commit() }.map_err(|e| format!("Commit after configure: {e}"))?;
        }

        let pipelines = LayerPipelines::new(&gpu.device, &gpu.queue);
        let dummy = gpu.target("dummy backdrop", size[0], size[1]);
        let mut scene = Scene::new(
            &gpu,
            &pipelines,
            &dummy,
            SceneOutput::Layer { origin: [0, 0], size, clear: wgpu::Color::TRANSPARENT },
        );
        let quads = [
            // Left: opaque red rounded square, inside the glass, below the scan row.
            Quad {
                rect: RectF { x: 40.0, y: 40.0, w: 40.0, h: 40.0 },
                corner_radius_px: 10.0,
                fill: Fill::Solid([0.9, 0.1, 0.1, 1.0]),
                image: None,
                opacity: 1.0,
            },
            // Right: half-transparent green disc.
            Quad {
                rect: RectF { x: size[0] as f32 - 80.0, y: 40.0, w: 40.0, h: 40.0 },
                corner_radius_px: 20.0,
                fill: Fill::Solid([0.1, 0.8, 0.2, 1.0]),
                image: None,
                opacity: 0.5,
            },
        ];
        let quad_ids = quads
            .iter()
            .enumerate()
            .map(|(i, q)| scene.insert(10 + i as i32, ItemKind::Quad(q.clone())))
            .collect();
        Ok(Self {
            gpu,
            adapter_name,
            surface,
            config,
            scene,
            frames: 0,
            quad_ids,
            _pipelines: pipelines,
            _dummy: dummy,
        })
    }

    /// Draws and presents one frame if the scene changed. Returns whether a frame was presented.
    pub fn draw(&mut self) -> Result<bool, String> {
        if !self.scene.prepare(&self.gpu).map_err(|e| e.to_string())? {
            return Ok(false);
        }
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            other => return Err(format!("surface not presentable: {}", describe(&other))),
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        self.scene.encode_layer(&mut encoder, &view, None);
        self.gpu.queue.submit([encoder.finish()]);
        self.gpu.queue.present(frame);
        self.frames += 1;
        Ok(true)
    }
}

fn describe(s: &wgpu::CurrentSurfaceTexture) -> &'static str {
    match s {
        wgpu::CurrentSurfaceTexture::Success(_) => "success",
        wgpu::CurrentSurfaceTexture::Suboptimal(_) => "suboptimal",
        wgpu::CurrentSurfaceTexture::Timeout => "timeout",
        wgpu::CurrentSurfaceTexture::Occluded => "occluded",
        wgpu::CurrentSurfaceTexture::Outdated => "outdated",
        wgpu::CurrentSurfaceTexture::Lost => "lost",
        _ => "other",
    }
}

/// The whole bar.
pub struct Bar {
    pub hwnd: HWND,
    pub comp: Option<WinComp>,
    pub dcomp: DComp,
    pub content: Content,
    pub opts: Options,
}

impl Bar {
    pub fn create(opts: Options) -> Result<Self, String> {
        let hwnd = create_window(&opts)?;
        let [_, _, w, h] = opts.rect;
        let (comp, dcomp) = match opts.order {
            Order::WinCompFirst => {
                let comp = WinComp::new(hwnd, &opts)?;
                let dcomp = DComp::new(hwnd)?;
                (comp, dcomp)
            }
            Order::DCompFirst => {
                let dcomp = DComp::new(hwnd)?;
                let comp = WinComp::new(hwnd, &opts)?;
                (comp, dcomp)
            }
        };
        let content = Content::new(&dcomp, [w as u32, h as u32], opts.commit)?;
        // SAFETY: plain call on the window made above.
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        let mut bar = Self { hwnd, comp: Some(comp), dcomp, content, opts };
        bar.content.draw()?;
        Ok(bar)
    }
}
