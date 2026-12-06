//! Startup: `Running::new` and the first snapshot that shows the bubble.

use std::{sync::Arc, time::Instant};

use dbb_glass::{SchemeState, Shape};
use dbb_win::{dpi::per_monitor_v2, surface::WindowSurface};
use winit::{
    dpi::{LogicalSize, PhysicalPosition, PhysicalSize},
    event_loop::{ActiveEventLoop, EventLoopProxy},
    platform::windows::WindowAttributesExtWindows,
    window::{Window, WindowLevel},
};

use crate::{
    app::UserEvent,
    capture::Snapshotter,
    cli::Args,
    gfx::{window_size, Gfx, PresentInfo, Scene},
    input_window::InputWindow,
    panel::{PanelStats, RefreshStats},
    report::ms,
    running::{
        refresh::{RectHistory, EXCLUDE_HISTORY},
        schedule::INITIAL_SNAPSHOT_DELAY,
        selftest::{drop_test::DropTest, snapshot::Snapshot},
        Applied, Backdrop, Bubble, PanelWin, Running, Timing,
    },
    settings::{self, Settings},
    win,
};

/// Prints the adapter and the present path.
fn print_adapter(present: &PresentInfo, gfx: &Gfx) {
    outln!(
        "adapter: {} ({:?}) | present: DirectComposition, alpha {}, {}, {} | timestamps: {}",
        present.adapter,
        gfx.gpu.info.backend,
        present.alpha_mode,
        present.format,
        present.present_mode,
        present.timestamps
    );
}

/// Starts the refresh hot key; the name to show in the panel.
fn start_hotkey(proxy: &EventLoopProxy<UserEvent>) -> String {
    let hotkey_proxy = proxy.clone();
    match win::spawn_hotkey(move || {
        let _ = hotkey_proxy.send_event(UserEvent::RefreshHotkey);
    }) {
        Ok(()) => win::HOTKEY_NAME.to_string(),
        Err(e) => {
            outln!("hotkey {} unavailable: {e}", win::HOTKEY_NAME);
            format!("{} unavailable", win::HOTKEY_NAME)
        }
    }
}

/// What the bubble's window and scene start out as.
fn applied_of(window_size: [u32; 2], settings: &Settings) -> Applied {
    Applied {
        window_size,
        shape: Shape::from_params(&settings.glass),
        card: settings.card,
        paused: settings.pause_capture,
    }
}

impl Running {
    pub(crate) fn new(
        args: &Args,
        proxy: &EventLoopProxy<UserEvent>,
        el: &ActiveEventLoop,
    ) -> Result<Self, String> {
        let defaults = Settings::default();
        let (settings, status) = load_settings(args, &defaults)?;
        let BubbleParts {
            window: bubble_window,
            input,
            gfx,
            surf,
            present,
            scene,
            window_size: window,
            monitor_origin,
        } = create_bubble(args, &settings, el)?;
        let panel = create_panel(el, &gfx, monitor_origin)?;

        print_adapter(&present, &gfx);
        let hotkey = start_hotkey(proxy);

        let mut run = Self {
            proxy: proxy.clone(),
            applied: applied_of(window, &settings),
            scheme: SchemeState::new(settings.glass.scheme),
            gfx,
            bubble: Bubble {
                window: bubble_window,
                surf,
                scene,
                drag: None,
            },
            input,
            panel,
            settings,
            defaults,
            live: None,
            snap: Snapshotter::new()?,
            backdrop: None,
            last_read: None,
            spare: Vec::new(),
            shown: false,
            hide_method: args.hide_method,
            flushes: args.flushes,
            refresh_runs: args.refresh_runs.max(1),
            refresh: RefreshStats {
                method: args.hide_method.name(),
                ..Default::default()
            },
            hotkey,
            present,
            timing: Timing::default(),
            stats: PanelStats::default(),
            status,
            panel_due: None,
            idle_due: None,
            bubble_retry: None,
            fade_due: None,
            initial_due: None,
            last_panel_paint: Instant::now(),
            snapshot: args.snapshot.clone().map(|p| Snapshot::new(p, args.live)),
            drop_test: args
                .drop_test
                .then(|| DropTest::new(args.drop_runs.max(1), args.drop_style)),
            drop_style: args.drop_style,
            backdrop_gen: 0,
            last_install: Instant::now(),
            rects: RectHistory::default(),
            frame_log: (args.drop_test || std::env::var_os("GLASS_PREVIEW_TRACE").is_some())
                .then(Vec::new),
            click_audit: None,
        };
        run.start(args, proxy)?;
        Ok(run)
    }

    /// The startup report, the first scheme and rect, and the first backdrop (live or snapshot).
    fn start(&mut self, args: &Args, proxy: &EventLoopProxy<UserEvent>) -> Result<(), String> {
        outln!("{}", self.affinity_line("startup"));
        outln!(
            "dpi: per-monitor v2 {} (rects are device pixels); drop-refresh margin {} px, history {} ms",
            if per_monitor_v2() { "yes" } else { "NO" },
            self.exclude_margin(),
            EXCLUDE_HISTORY.as_millis()
        );
        outln!("{}", self.stage_line());
        // Pinned scheme modes need no measurement: take the value now.
        self.scheme_retarget();
        self.record_rect();

        if args.live {
            self.set_live(true, proxy)?;
        } else {
            self.initial_due = Some(Instant::now() + INITIAL_SNAPSHOT_DELAY);
        }
        self.panel.window.request_redraw();
        Ok(())
    }

    /// Startup, default mode: grab the monitor while the bubble has never been on screen,
    /// then show it.
    pub(super) fn initial_snapshot(&mut self) -> Result<(), String> {
        let monitor = self.monitor_now().ok_or("no monitor under the bubble")?;
        let grab = self.snap.grab(monitor)?;
        outln!(
            "snapshot backdrop: monitor {}x{} at ({}, {}), first frame {:.1} ms, grab {:.1} ms",
            monitor.w,
            monitor.h,
            monitor.x,
            monitor.y,
            ms(grab.first_frame),
            ms(grab.total)
        );
        self.read_snapshot_region(true);
        self.show_first_time();
        Ok(())
    }

    pub(super) fn show_first_time(&mut self) {
        if !self.shown {
            // winit's own show, so its window state matches; later hides go through `win::hide`.
            self.bubble.window.set_visible(true);
            self.follow_input_window();
            self.input.show();
            self.shown = true;
            if let (Some(snap), Some(b)) = (self.snapshot.as_mut(), self.backdrop.as_ref()) {
                // Taken before the bubble was ever on screen: clean by construction.
                snap.baseline = Some(Backdrop {
                    bgra: b.bgra.clone(),
                    size: b.size,
                });
            }
            self.bubble.window.request_redraw();
        }
    }
}

/// The settings file named by `--settings`, else the default one. A named file that is missing
/// or broken is an error; the default one falls back to the defaults and says so in the status.
fn load_settings(args: &Args, defaults: &Settings) -> Result<(Settings, String), String> {
    let settings_file = args
        .settings
        .clone()
        .unwrap_or_else(settings::settings_path);
    let mut status = String::new();
    let settings = if settings_file.exists() {
        match settings::load_file(&settings_file, defaults) {
            Ok(s) => {
                status = format!("loaded {}", settings_file.display());
                outln!("settings: {status}");
                s
            }
            Err(e) if args.settings.is_some() => return Err(e),
            Err(e) => {
                status = format!("{e}; using defaults");
                defaults.clone()
            }
        }
    } else if args.settings.is_some() {
        return Err(format!("{}: not found", settings_file.display()));
    } else {
        defaults.clone()
    };
    Ok((settings, status))
}

/// What `create_bubble` hands to `Running::new`.
struct BubbleParts {
    window: Arc<Window>,
    input: InputWindow,
    gfx: Gfx,
    surf: WindowSurface,
    present: PresentInfo,
    scene: Scene,
    /// Size of the bubble window (glass plus stage).
    window_size: [u32; 2],
    /// Top-left of the primary monitor: the control panel opens next to it.
    monitor_origin: (i32, i32),
}

/// The bubble window, its input window, the GPU state and the scene.
fn create_bubble(
    args: &Args,
    settings: &Settings,
    el: &ActiveEventLoop,
) -> Result<BubbleParts, String> {
    // Bubble window: borderless, transparent (no redirection bitmap: the content is a
    // DirectComposition swap chain with premultiplied alpha), always on top. Created
    // hidden: the first backdrop is grabbed before it is ever on screen. No display
    // affinity is set here or anywhere else.
    let window = window_size(settings);
    let size = PhysicalSize::new(window[0], window[1]);
    let monitor = el.primary_monitor();
    let (mx, my, mw, mh) = monitor
        .as_ref()
        .map(|m| {
            (
                m.position().x,
                m.position().y,
                m.size().width,
                m.size().height,
            )
        })
        .unwrap_or((0, 0, 1920, 1080));
    let centre = args
        .centre
        .unwrap_or((mx + (mw / 2) as i32, my + (mh / 2) as i32));
    let pos = PhysicalPosition::new(
        centre.0 - (size.width / 2) as i32,
        centre.1 - (size.height / 2) as i32,
    );
    let bubble_window = Arc::new(
        el.create_window(
            Window::default_attributes()
                .with_title("glass bubble")
                .with_decorations(false)
                .with_transparent(true)
                .with_no_redirection_bitmap(true)
                .with_skip_taskbar(true)
                .with_resizable(false)
                .with_window_level(WindowLevel::AlwaysOnTop)
                .with_inner_size(size)
                .with_position(pos)
                .with_visible(false),
        )
        .map_err(|e| format!("create bubble window: {e}"))?,
    );
    // The bubble itself takes no input at all (WS_EX_TRANSPARENT | WS_EX_LAYERED): every
    // click reaches the window below, whatever program owns it. The glass takes input
    // through the invisible input window shaped like it (`dbb_win::hit_test`).
    bubble_window
        .set_cursor_hittest(false)
        .map_err(|e| format!("make the bubble click-through: {e}"))?;
    let mut input = InputWindow::create(el, pos, size)?;
    let input_size = input.window().inner_size();
    input.shape_to(
        Shape::from_params(&settings.glass),
        [input_size.width, input_size.height],
    )?;

    let (gfx, surf, present) = Gfx::new(bubble_window.clone())?;
    let scene = Scene::new(&gfx, [size.width, size.height], settings);

    Ok(BubbleParts {
        window: bubble_window,
        input,
        gfx,
        surf,
        present,
        scene,
        window_size: window,
        monitor_origin: (mx, my),
    })
}

/// The control panel: a normal window with egui.
fn create_panel(el: &ActiveEventLoop, gfx: &Gfx, (mx, my): (i32, i32)) -> Result<PanelWin, String> {
    let panel_window = Arc::new(
        el.create_window(
            Window::default_attributes()
                .with_title("glass-preview controls")
                .with_inner_size(LogicalSize::new(560.0, 880.0))
                .with_position(PhysicalPosition::new(mx + 40, my + 40)),
        )
        .map_err(|e| format!("create panel window: {e}"))?,
    );
    let (panel_surf, panel_format) = gfx.panel_surface(panel_window.clone())?;
    let ctx = egui::Context::default();
    let state = egui_winit::State::new(
        ctx.clone(),
        egui::ViewportId::ROOT,
        &*panel_window,
        Some(panel_window.scale_factor() as f32),
        panel_window.theme(),
        Some(gfx.gpu.device.limits().max_texture_dimension_2d as usize),
    );
    let renderer = egui_wgpu::Renderer::new(
        &gfx.gpu.device,
        panel_format,
        egui_wgpu::RendererOptions::default(),
    );
    Ok(PanelWin {
        window: panel_window,
        surf: panel_surf,
        ctx,
        state,
        renderer,
        repaint_at: None,
    })
}
