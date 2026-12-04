//! glass-preview: a Liquid Glass bubble floating on the real desktop (refracting what is
//! behind it) plus an egui control panel with every shader parameter.
//!
//! ```text
//! cargo run --manifest-path spikes/glass-preview/Cargo.toml
//! cargo run --manifest-path spikes/glass-preview/Cargo.toml -- --snapshot out/snapshot.png
//! ```
//!
//! The backdrop is a snapshot of the desktop (default: no window ever has a display
//! affinity). A drop re-grabs everything except the bubble's own rect, with the bubble still
//! on screen (no flicker). The hotkey, the button and a monitor change run a clean refresh:
//! the bubble is cloaked for about one display frame, the new frame is presented, then it is
//! uncloaked. "Live backdrop" is an opt-in mode that keeps a capture session running and
//! excludes the bubble from capture (`WDA_EXCLUDEFROMCAPTURE`).
//!
//! Options (all optional, see README.md):
//!   --snapshot PATH     self-test: grab, render, prove the backdrop has no bubble in it, write PNGs, exit
//!   --drop-test         self-test: 30 simulated drops, per-frame log, cache purity, visible-gap measurement
//!   --drop-runs N       drops in the drop test (default 30)
//!   --drop-style S      around (default), clean or legacy: which refresh a drop runs in the drop test
//!   --settings PATH     load this settings file instead of settings.json
//!   --centre X,Y        bubble centre in virtual-desktop pixels (default: primary monitor centre)
//!   --live              start in live backdrop mode (sets the display affinity)
//!   --no-exclude        with --live: do not set the display affinity (dev control test)
//!   --hide-method M     cloak (default) or hide: how the bubble leaves the screen for a clean refresh
//!   --flushes N         clean refresh: DWM frames to wait after hiding (default 1)
//!   --refresh-runs N    refreshes per hide method in the self-test (default 5)

mod capture;
mod gfx;
mod panel;
mod settings;
mod win;

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{atomic::AtomicBool, Arc, Mutex},
    time::{Duration, Instant},
};

use capture::{Capture, FrameWatcher, Region, Snapshotter, WatchFrame};
use gfx::{Gfx, PresentInfo, Scene, SurfaceWin, STAGE_PX};
use panel::{Action, PanelStats, RefreshStats};
use settings::{Card, Settings};
use win::HideMethod;
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition, PhysicalSize},
    event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::{Key, NamedKey},
    platform::windows::WindowAttributesExtWindows,
    window::{CursorIcon, Window, WindowId, WindowLevel},
};

const USAGE: &str = "glass-preview [--snapshot PATH] [--drop-test] [--drop-runs N] [--drop-style around|clean|legacy] [--settings PATH] [--centre X,Y] [--live] [--no-exclude] [--hide-method cloak|hide] [--flushes N] [--refresh-runs N]";

const STATS_INTERVAL: Duration = Duration::from_millis(250);
const IDLE_AFTER: Duration = Duration::from_millis(350);
const INITIAL_SNAPSHOT_DELAY: Duration = Duration::from_millis(500);

/// Safety margin around the bubble's rect that a drop refresh never takes from the new frame.
const EXCLUDE_MARGIN_PX: i32 = 2;
/// How far back the bubble's rects count as "where the bubble may be in the frame". A captured
/// frame can be a vblank or two older than the last move, so a drop right after a fast drag
/// excludes the recent positions too, not only the final one.
const EXCLUDE_HISTORY: Duration = Duration::from_millis(250);
/// Rects within one bucket are united into one box (a drag makes hundreds of rects).
const EXCLUDE_BUCKET: Duration = Duration::from_millis(8);

#[derive(Debug)]
enum UserEvent {
    /// Live backdrop: a captured rect is waiting in `Capture::take`.
    CaptureReady,
    /// The global refresh hotkey was pressed.
    RefreshHotkey,
}

/// What a drop (end of a drag that moved the bubble) runs. `Around` is the app's behaviour;
/// the other two exist for the drop self-test, to measure what they cost on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DropStyle {
    /// Grab with the bubble visible, keep the bubble's pixels from the previous snapshot.
    Around,
    /// The clean refresh (cloak, grab, present, uncloak), as the hotkey runs it.
    Clean,
    /// The first version: cloak, wait, grab, uncloak, and only then render the new frame.
    Legacy,
}

/// Order of a clean refresh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RefreshOrder {
    /// New frame rendered and presented before the uncloak.
    PresentFirst,
    /// The first version (new frame only after the uncloak), kept for before/after
    /// measurements in the self-test.
    Legacy,
}

struct Args {
    snapshot: Option<PathBuf>,
    drop_test: bool,
    drop_runs: usize,
    drop_style: DropStyle,
    settings: Option<PathBuf>,
    centre: Option<(i32, i32)>,
    live: bool,
    no_exclude: bool,
    hide_method: HideMethod,
    flushes: u32,
    refresh_runs: usize,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        snapshot: None,
        drop_test: false,
        drop_runs: 30,
        drop_style: DropStyle::Around,
        settings: None,
        centre: None,
        live: false,
        no_exclude: false,
        hide_method: HideMethod::Cloak,
        flushes: 1,
        refresh_runs: 5,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--snapshot" => args.snapshot = Some(PathBuf::from(value("--snapshot")?)),
            "--drop-test" => args.drop_test = true,
            "--drop-runs" => {
                args.drop_runs = value("--drop-runs")?
                    .parse()
                    .map_err(|e| format!("--drop-runs: {e}"))?
            }
            "--drop-style" => {
                args.drop_style = match value("--drop-style")?.as_str() {
                    "around" => DropStyle::Around,
                    "clean" => DropStyle::Clean,
                    "legacy" => DropStyle::Legacy,
                    other => return Err(format!("unknown drop style {other}")),
                }
            }
            "--settings" => args.settings = Some(PathBuf::from(value("--settings")?)),
            "--centre" | "--center" => {
                let v = value("--centre")?;
                let (x, y) = v.split_once(',').ok_or("--centre wants X,Y")?;
                args.centre = Some((
                    x.trim().parse().map_err(|e| format!("--centre: {e}"))?,
                    y.trim().parse().map_err(|e| format!("--centre: {e}"))?,
                ));
            }
            "--live" => args.live = true,
            "--no-exclude" => args.no_exclude = true,
            "--hide-method" => {
                args.hide_method = match value("--hide-method")?.as_str() {
                    "cloak" => HideMethod::Cloak,
                    "hide" => HideMethod::Hide,
                    other => return Err(format!("unknown hide method {other}")),
                }
            }
            "--flushes" => {
                args.flushes = value("--flushes")?
                    .parse()
                    .map_err(|e| format!("--flushes: {e}"))?
            }
            "--refresh-runs" => {
                args.refresh_runs = value("--refresh-runs")?
                    .parse()
                    .map_err(|e| format!("--refresh-runs: {e}"))?
            }
            "--help" | "-h" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(args)
}

fn main() -> ExitCode {
    win::make_dpi_aware();
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let event_loop = match EventLoop::<UserEvent>::with_user_event().build() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("error: event loop: {e}");
            return ExitCode::FAILURE;
        }
    };
    let proxy = event_loop.create_proxy();
    let mut app = App::new(args, proxy);
    if let Err(e) = event_loop.run_app(&mut app) {
        eprintln!("error: {e}");
        return ExitCode::FAILURE;
    }
    // `app` drops here, which stops any capture session.
    let failure = app.failure.take();
    drop(app);
    match failure {
        Some(msg) => {
            eprintln!("error: {msg}");
            ExitCode::FAILURE
        }
        None if SNAPSHOT_FAILED.load(std::sync::atomic::Ordering::SeqCst) => ExitCode::FAILURE,
        None => ExitCode::SUCCESS,
    }
}

// ---------------------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------------------

struct Drag {
    /// Cursor offset from the window's top-left corner when the button went down.
    grab: (i32, i32),
    /// The window actually moved (a plain click does not refresh the backdrop).
    moved: bool,
}

struct Bubble {
    window: Arc<Window>,
    surf: SurfaceWin,
    scene: Scene,
    drag: Option<Drag>,
}

struct PanelWin {
    window: Arc<Window>,
    surf: SurfaceWin,
    ctx: egui::Context,
    state: egui_winit::State,
    renderer: egui_wgpu::Renderer,
    /// When egui itself asked for another frame (animation, tooltip delay).
    repaint_at: Option<Instant>,
}

/// The last rect handed to the GPU, kept on the CPU for the card toggle and the PNG exports.
struct Backdrop {
    bgra: Vec<u8>,
    size: [u32; 2],
}

#[derive(Default)]
struct Timing {
    last_render: Option<Instant>,
    interval: f32,
    ema_fps: f32,
    cpu_ms: f32,
    renders: u64,
}

/// What `apply_settings` last saw, to find out what changed.
struct Applied {
    glass_size: [u32; 2],
    card: Card,
    paused: bool,
}

/// Where the bubble's window has been recently, to know what a captured frame may have shown.
#[derive(Default)]
struct RectHistory {
    entries: VecDeque<(Instant, win::Edges)>,
}

impl RectHistory {
    fn record(&mut self, rect: win::Edges) {
        let now = Instant::now();
        if self.entries.back().map(|e| e.1) != Some(rect) {
            self.entries.push_back((now, rect));
        } else if let Some(last) = self.entries.back_mut() {
            last.0 = now;
        }
        while self
            .entries
            .front()
            .is_some_and(|e| now.duration_since(e.0) > Duration::from_secs(2))
        {
            self.entries.pop_front();
        }
    }

    /// Boxes that cover every rect from the last `EXCLUDE_HISTORY` (and the newest rect
    /// whatever its age), one box per `EXCLUDE_BUCKET`.
    fn recent(&self) -> Vec<win::Edges> {
        let now = Instant::now();
        let mut out: Vec<(Instant, win::Edges)> = Vec::new();
        for (i, (t, r)) in self.entries.iter().enumerate() {
            let newest = i + 1 == self.entries.len();
            if !newest && now.duration_since(*t) > EXCLUDE_HISTORY {
                continue;
            }
            match out.last_mut() {
                Some((start, b)) if t.duration_since(*start) < EXCLUDE_BUCKET => {
                    *b = (b.0.min(r.0), b.1.min(r.1), b.2.max(r.2), b.3.max(r.3));
                }
                _ => out.push((*t, *r)),
            }
        }
        out.into_iter().map(|(_, r)| r).collect()
    }
}

/// One presented bubble frame, for the self-test's per-frame log.
struct FrameRec {
    n: u64,
    at: Instant,
    /// Backdrop generation the texture held when the frame was drawn.
    gen: u64,
    /// The frame included the two blur passes.
    blur: bool,
    /// `win::HIDE_CALLS` when the frame was presented.
    hides: u64,
    cloaked: bool,
    visible: bool,
}

struct Running {
    proxy: EventLoopProxy<UserEvent>,
    gfx: Gfx,
    bubble: Bubble,
    panel: PanelWin,
    settings: Settings,
    defaults: Settings,
    applied: Applied,
    /// Live backdrop session; `Some` exactly while the live mode is on.
    live: Option<Capture>,
    /// Snapshot backdrop (default mode).
    snap: Snapshotter,
    backdrop: Option<Backdrop>,
    /// Region (monitor-local) of the last snapshot read, to skip repeats.
    last_read: Option<Region>,
    spare: Vec<u8>,
    /// The bubble has been shown once (the first backdrop exists).
    shown: bool,
    hide_method: HideMethod,
    flushes: u32,
    refresh_runs: usize,
    refresh: RefreshStats,
    hotkey: String,
    present: PresentInfo,
    timing: Timing,
    stats: PanelStats,
    status: String,
    /// Bubble rendered since the panel was last drawn: refresh the numbers (throttled).
    panel_due: Option<Instant>,
    /// One shot after the last render: redraw the panel once more so it shows "idle".
    idle_due: Option<Instant>,
    /// The bubble's swap chain was not ready (occluded, timeout): try once more then.
    bubble_retry: Option<Instant>,
    /// Snapshot mode: when to take the first backdrop. A short wait after the windows
    /// appear, so the desktop has settled (a full-screen app minimises when the panel
    /// takes focus) and the bubble is still hidden.
    initial_due: Option<Instant>,
    last_panel_paint: Instant,
    snapshot: Option<Snapshot>,
    drop_test: Option<DropTest>,
    drop_style: DropStyle,
    /// Counts installed backdrops (1, 2, ...); see `Scene::gen`.
    backdrop_gen: u64,
    /// When the newest backdrop was installed (self-test: which frames came after it).
    last_install: Instant,
    /// Rects of the bubble's window over the last moments, for the drop refresh.
    rects: RectHistory,
    /// Per-frame log of the bubble; only kept while a self-test (or trace) wants it.
    frame_log: Option<Vec<FrameRec>>,
    no_exclude: bool,
}

/// `GLASS_PREVIEW_TRACE=1`: once a second, how many events of each kind were handled.
/// Found a 100 % CPU redraw loop once; kept because idle cost is a requirement.
struct Trace {
    counts: std::collections::BTreeMap<String, u32>,
    since: Instant,
}

impl Trace {
    fn count(&mut self, what: String) {
        *self.counts.entry(what).or_default() += 1;
    }

    fn flush(&mut self) {
        if self.since.elapsed() >= Duration::from_secs(1) {
            let line: Vec<String> = self
                .counts
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect();
            eprintln!("trace/s: {}", line.join(" "));
            self.counts.clear();
            self.since = Instant::now();
        }
    }
}

struct App {
    args: Args,
    proxy: EventLoopProxy<UserEvent>,
    run: Option<Running>,
    failure: Option<String>,
    trace: Option<Trace>,
}

impl App {
    fn new(args: Args, proxy: EventLoopProxy<UserEvent>) -> Self {
        Self {
            args,
            proxy,
            run: None,
            failure: None,
            trace: std::env::var_os("GLASS_PREVIEW_TRACE").map(|_| Trace {
                counts: Default::default(),
                since: Instant::now(),
            }),
        }
    }

    fn fail(&mut self, el: &ActiveEventLoop, msg: String) {
        self.failure = Some(msg);
        el.exit();
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.run.is_some() {
            return;
        }
        el.set_control_flow(ControlFlow::Wait);
        match Running::new(&self.args, &self.proxy, el) {
            Ok(run) => self.run = Some(run),
            Err(e) => self.fail(el, e),
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, event: UserEvent) {
        if let Some(t) = &mut self.trace {
            t.count(format!("{event:?}"));
        }
        let Some(run) = self.run.as_mut() else {
            return;
        };
        let result = match event {
            UserEvent::CaptureReady => run.on_capture(el),
            UserEvent::RefreshHotkey => {
                run.refresh_backdrop("hotkey");
                Ok(())
            }
        };
        if let Err(e) = result {
            self.fail(el, e);
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(run) = self.run.as_mut() else {
            return;
        };
        if let Some(t) = &mut self.trace {
            let who = if id == run.bubble.window.id() {
                "bubble"
            } else {
                "panel"
            };
            let name = format!("{event:?}");
            let kind = name.split(['(', ' ', '{']).next().unwrap_or("?");
            t.count(format!("{who}:{kind}"));
        }
        let result = if id == run.bubble.window.id() {
            run.bubble_event(el, &self.proxy, event)
        } else if id == run.panel.window.id() {
            run.panel_event(el, &self.proxy, event)
        } else {
            Ok(())
        };
        if let Err(e) = result {
            self.fail(el, e);
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(run) = self.run.as_mut() else {
            return;
        };
        if let Some(t) = &mut self.trace {
            t.count("about_to_wait".into());
            t.flush();
        }
        let wake = run.schedule(el, &self.proxy);
        el.set_control_flow(match wake {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        });
    }
}

impl Running {
    fn new(
        args: &Args,
        proxy: &EventLoopProxy<UserEvent>,
        el: &ActiveEventLoop,
    ) -> Result<Self, String> {
        let defaults = Settings::default();
        let settings_file = args
            .settings
            .clone()
            .unwrap_or_else(settings::settings_path);
        let mut status = String::new();
        let settings = if settings_file.exists() {
            match settings::load_file(&settings_file, &defaults) {
                Ok(s) => {
                    status = format!("loaded {}", settings_file.display());
                    println!("settings: {status}");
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

        // Bubble window: borderless, transparent (no redirection bitmap: the content is a
        // DirectComposition swap chain with premultiplied alpha), always on top. Created
        // hidden: the first backdrop is grabbed before it is ever on screen. No display
        // affinity is set here or anywhere else, unless live mode is switched on.
        let glass = settings.glass_size();
        let size = PhysicalSize::new(glass[0] + 2 * STAGE_PX, glass[1] + 2 * STAGE_PX);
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
        bubble_window.set_cursor(CursorIcon::Move);

        let (gfx, surf, present) = Gfx::new(bubble_window.clone())?;
        let scene = Scene::new(&gfx, [size.width, size.height], &settings);

        // Control panel: a normal window with egui.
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

        println!(
            "adapter: {} ({:?}) | present: DirectComposition, alpha {}, {}, {} | timestamps: {}",
            present.adapter,
            gfx.gpu.info.backend,
            present.alpha_mode,
            present.format,
            present.present_mode,
            present.timestamps
        );

        let hotkey_proxy = proxy.clone();
        let hotkey = match win::spawn_hotkey(move || {
            let _ = hotkey_proxy.send_event(UserEvent::RefreshHotkey);
        }) {
            Ok(()) => win::HOTKEY_NAME.to_string(),
            Err(e) => {
                println!("hotkey {} unavailable: {e}", win::HOTKEY_NAME);
                format!("{} unavailable", win::HOTKEY_NAME)
            }
        };

        let mut run = Self {
            proxy: proxy.clone(),
            applied: Applied {
                glass_size: glass,
                card: settings.card,
                paused: settings.pause_capture,
            },
            gfx,
            bubble: Bubble {
                window: bubble_window,
                surf,
                scene,
                drag: None,
            },
            panel: PanelWin {
                window: panel_window,
                surf: panel_surf,
                ctx,
                state,
                renderer,
                repaint_at: None,
            },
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
            no_exclude: args.no_exclude,
        };
        println!("{}", run.affinity_line("startup"));
        println!(
            "dpi: per-monitor v2 {} (rects are device pixels); drop-refresh margin {} px, history {} ms",
            if win::per_monitor_v2() { "yes" } else { "NO" },
            run.exclude_margin(),
            EXCLUDE_HISTORY.as_millis()
        );
        run.record_rect();

        if args.live {
            run.set_live(true, proxy)?;
        } else {
            run.initial_due = Some(Instant::now() + INITIAL_SNAPSHOT_DELAY);
        }
        run.panel.window.request_redraw();
        Ok(run)
    }

    // -------------------------------------------------------------------------------
    // Geometry
    // -------------------------------------------------------------------------------

    /// Top-left of the bubble's client area on the virtual desktop.
    fn window_pos(&self) -> (i32, i32) {
        self.bubble
            .window
            .inner_position()
            .map(|p| (p.x, p.y))
            .unwrap_or((0, 0))
    }

    fn window_size(&self) -> [u32; 2] {
        let s = self.bubble.window.inner_size();
        [s.width, s.height]
    }

    fn glass_centre(&self) -> (i32, i32) {
        let (x, y) = self.window_pos();
        let [w, h] = self.window_size();
        (x + (w / 2) as i32, y + (h / 2) as i32)
    }

    fn monitor_now(&self) -> Option<win::MonitorInfo> {
        let (cx, cy) = self.glass_centre();
        win::monitor_at(cx, cy)
    }

    fn region_on(&self, monitor: &win::MonitorInfo) -> Region {
        let (x, y) = self.window_pos();
        let [w, h] = self.window_size();
        Region {
            x: x - monitor.x,
            y: y - monitor.y,
            w,
            h,
        }
    }

    /// Keeps the surface and the scene at the window's real size.
    fn sync_bubble_size(&mut self) {
        let [w, h] = self.window_size();
        self.bubble.surf.resize(&self.gfx.gpu.device, w, h);
        if self.bubble.scene.size != [w, h] && w > 0 && h > 0 {
            self.bubble.scene = Scene::new(&self.gfx, [w, h], &self.settings);
            self.last_read = None;
            self.restore_backdrop();
        }
    }

    // -------------------------------------------------------------------------------
    // Backdrop: snapshot (default) and live (opt-in)
    // -------------------------------------------------------------------------------

    fn affinity_line(&self, when: &str) -> String {
        format!(
            "display affinity ({when}): bubble={} panel={}",
            win::display_affinity(&self.bubble.window),
            win::display_affinity(&self.panel.window)
        )
    }

    fn failure_exit(&mut self, el: &ActiveEventLoop, msg: String) {
        let _ = msg;
        fail_snapshot();
        el.exit();
    }

    /// Startup, default mode: grab the monitor while the bubble has never been on screen,
    /// then show it.
    fn initial_snapshot(&mut self) -> Result<(), String> {
        let monitor = self.monitor_now().ok_or("no monitor under the bubble")?;
        let grab = self.snap.grab(monitor)?;
        println!(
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

    fn show_first_time(&mut self) {
        if !self.shown {
            // winit's own show, so its window state matches; later hides go through `win::hide`.
            self.bubble.window.set_visible(true);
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

    /// Snapshot mode: reads the bubble's rect out of the snapshot. `force` also repeats an
    /// identical read.
    fn read_snapshot_region(&mut self, force: bool) {
        let Some(monitor) = self.snap.monitor() else {
            return;
        };
        let region = self.region_on(&monitor);
        if !force && self.last_read == Some(region) {
            return;
        }
        let spare = std::mem::take(&mut self.spare);
        if let Some(bgra) = self.snap.read(region, spare) {
            self.last_read = Some(region);
            self.install_backdrop(bgra, [region.w, region.h]);
        }
    }

    /// Makes `bgra` the backdrop: remember it on the CPU, put it on the GPU (unless the
    /// test card is showing) and redraw.
    fn install_backdrop(&mut self, bgra: Vec<u8>, size: [u32; 2]) {
        if let Some(old) = self.backdrop.replace(Backdrop { bgra, size }) {
            self.spare = old.bgra;
        }
        self.backdrop_gen += 1;
        self.last_install = Instant::now();
        self.sync_bubble_size();
        // A flat test card (dark, light) is its own backdrop; everything else (the real look,
        // the probe) refracts the captured one.
        if self.bubble.scene.size == size && self.settings.card.level().is_none() {
            if let Some(b) = &self.backdrop {
                self.bubble.scene.upload(&self.gfx, &b.bgra);
                self.bubble.scene.gen = self.backdrop_gen;
            }
        }
        self.bubble.window.request_redraw();
    }

    /// Puts the right pixels into a fresh or changed backdrop texture: the test card, or
    /// the last backdrop if it fits.
    fn restore_backdrop(&mut self) {
        let size = self.bubble.scene.size;
        if let Some(level) = self.settings.card.level() {
            let v = (level * 255.0).round() as u8;
            let flat = vec![v; (size[0] * size[1] * 4) as usize];
            self.bubble.scene.upload(&self.gfx, &flat);
            self.bubble.scene.gen = 0;
        } else if let Some(b) = &self.backdrop {
            if b.size == size {
                self.bubble.scene.upload(&self.gfx, &b.bgra);
                self.bubble.scene.gen = self.backdrop_gen;
            }
        }
    }

    /// Safety margin of the drop refresh. Rects are device pixels (per-monitor DPI v2); if the
    /// process were not aware, the window rect could be off by a scale step, so widen it.
    fn exclude_margin(&self) -> i32 {
        if win::per_monitor_v2() {
            EXCLUDE_MARGIN_PX
        } else {
            EXCLUDE_MARGIN_PX + self.bubble.window.scale_factor().ceil() as i32
        }
    }

    /// Remembers where the bubble's window is now.
    fn record_rect(&mut self) {
        if let Some(r) = win::window_rect(&self.bubble.window) {
            self.rects.record(r);
        }
    }

    /// Monitor-local regions the drop refresh must not take from the new frame: the bubble's
    /// window rect now and over the last moments, plus the margin.
    fn exclusion_regions(&mut self, monitor: &win::MonitorInfo) -> Vec<Region> {
        self.record_rect();
        let m = self.exclude_margin();
        self.rects
            .recent()
            .into_iter()
            .map(|(l, t, r, b)| Region {
                x: l - m - monitor.x,
                y: t - m - monitor.y,
                w: (r - l + 2 * m).max(0) as u32,
                h: (b - t + 2 * m).max(0) as u32,
            })
            .collect()
    }

    /// Clean refresh: takes the bubble off the screen, grabs the monitor without it, puts it
    /// back. Used by the hotkey, the button and a monitor change (`RefreshOrder::PresentFirst`):
    ///
    /// 1. The bubble's current frame is presented first, so the frame DWM holds is correct.
    /// 2. Cloak, `DwmFlush`, then a new capture session: its first frame is the screen without
    ///    the bubble. (A session started before the cloak let bubble pixels into the cache in
    ///    6 of 30 runs, see the drop test with `--drop-style clean`.)
    /// 3. The new backdrop is uploaded and the new frame presented while still cloaked, so the
    ///    first frame the owner sees after the uncloak is already the new one.
    ///
    /// The bubble is shown again whatever happens.
    fn refresh_backdrop(&mut self, why: &str) -> Option<Duration> {
        self.refresh_with(why, RefreshOrder::PresentFirst)
    }

    fn refresh_with(&mut self, why: &str, order: RefreshOrder) -> Option<Duration> {
        if self.live.is_some() {
            self.status = "live backdrop is always current; nothing to refresh".into();
            return None;
        }
        if !self.shown {
            return None;
        }
        let monitor = self.monitor_now()?;
        let window = self.bubble.window.clone();
        if order == RefreshOrder::PresentFirst {
            // The frame DWM holds while the bubble is gone must be the current one.
            self.render_bubble();
        }
        let started = Instant::now();
        let mut method = self.hide_method;
        if win::hide(&window, method).is_err() && method == HideMethod::Cloak {
            // Cloaking was refused: fall back to hiding for good.
            method = HideMethod::Hide;
            self.hide_method = method;
            let _ = win::hide(&window, method);
        }
        // Wait for DWM to compose without the bubble, then start the session: the first frame
        // of a new session is the screen as it is now. (A session started before the hide
        // cannot be trusted: DWM can still compose one frame with the bubble after the hide
        // call returned, and that frame would put bubble pixels into the cache.)
        for _ in 0..self.flushes {
            win::dwm_flush();
        }
        let grab = self.snap.grab(monitor);
        let grab = match order {
            RefreshOrder::PresentFirst => {
                if grab.is_ok() {
                    self.read_snapshot_region(true);
                    // The new frame is queued with DWM while the bubble is still cloaked, so
                    // the first frame the owner sees after the uncloak is the new one.
                    self.render_bubble();
                }
                let _ = win::show(&window, method);
                grab
            }
            RefreshOrder::Legacy => {
                let _ = win::show(&window, method);
                if grab.is_ok() {
                    self.read_snapshot_region(true);
                }
                grab
            }
        };
        let hidden = started.elapsed();

        match grab {
            Ok(info) => {
                let r = &mut self.refresh;
                r.count += 1;
                r.last_hidden = hidden;
                r.max_hidden = r.max_hidden.max(hidden);
                r.last_grab = info.total;
                r.method = method.name();
                self.status = format!(
                    "backdrop refreshed: bubble hidden {:.1} ms ({})",
                    ms(hidden),
                    method.name()
                );
                if why != "self-test" {
                    println!(
                        "backdrop refresh ({why}): bubble hidden {:.1} ms with {}, grab {:.1} ms (frame wanted after {:.1} ms)",
                        ms(hidden),
                        method.name(),
                        ms(info.total),
                        ms(info.first_frame)
                    );
                }
            }
            Err(e) => self.status = format!("backdrop refresh failed (bubble shown again): {e}"),
        }
        self.panel_stats_changed();
        self.panel.window.request_redraw();
        Some(hidden)
    }

    /// Drop refresh: the bubble stays on screen the whole time. The monitor is grabbed with it
    /// visible and every pixel outside the bubble's rect (now and over the last moments, plus
    /// the margin) is taken from that frame; inside it the previous snapshot is kept, so no
    /// pixel of the bubble ever enters the cache. The pixels under the bubble are as old as
    /// the last time the bubble was elsewhere, which is the price of not hiding it.
    ///
    /// Falls back to the clean refresh when there is no clean snapshot of this monitor yet.
    fn refresh_around(&mut self, why: &str) -> bool {
        if self.live.is_some() || !self.shown {
            return false;
        }
        let Some(monitor) = self.monitor_now() else {
            return false;
        };
        if self.snap.monitor().map(|m| m.handle) != Some(monitor.handle) {
            return self.refresh_backdrop(why).is_some();
        }
        // The bubble has stopped: let DWM compose its final position before grabbing, so the
        // frame cannot show it somewhere else (the history covers the rest).
        win::dwm_flush();
        let keep = self.exclusion_regions(&monitor);
        let started = Instant::now();
        match self.snap.grab_around(monitor, &keep) {
            Ok(info) => {
                let r = &mut self.refresh;
                r.around_count += 1;
                r.last_around = info.total;
                self.status = format!(
                    "backdrop refreshed around the bubble in {:.1} ms (bubble never hidden)",
                    ms(started.elapsed())
                );
                println!(
                    "backdrop refresh ({why}): around the bubble, {} excluded rect(s), grab {:.1} ms, bubble never hidden",
                    keep.len(),
                    ms(info.total)
                );
                self.read_snapshot_region(true);
            }
            Err(e) => {
                self.status = format!("drop refresh failed: {e}");
                return false;
            }
        }
        self.panel_stats_changed();
        self.panel.window.request_redraw();
        true
    }

    /// The end of a drag. A plain click (no move) does nothing.
    fn end_drag(&mut self, moved: bool) {
        if !(moved && self.settings.auto_refresh_on_drop && self.live.is_none()) {
            return;
        }
        match self.drop_style {
            DropStyle::Around => {
                self.refresh_around("drop");
            }
            DropStyle::Clean => {
                self.refresh_with("drop", RefreshOrder::PresentFirst);
            }
            DropStyle::Legacy => {
                self.refresh_with("drop", RefreshOrder::Legacy);
            }
        }
    }

    /// Switches the live backdrop on or off. On: sets the display affinity and starts a
    /// capture session. Off: removes the affinity at once, stops the session, takes a
    /// fresh snapshot.
    fn set_live(&mut self, on: bool, proxy: &EventLoopProxy<UserEvent>) -> Result<(), String> {
        if on == self.live.is_some() {
            return Ok(());
        }
        if on {
            if !self.no_exclude {
                win::set_capture_exclusion(&self.bubble.window, true)
                    .map_err(|e| format!("SetWindowDisplayAffinity: {e}"))?;
            }
            println!("{}", self.affinity_line("live backdrop on"));
            self.start_live(proxy)?;
            self.status = "live backdrop on: the bubble has WDA_EXCLUDEFROMCAPTURE".into();
        } else {
            self.live = None; // stops the session
            if let Err(e) = win::set_capture_exclusion(&self.bubble.window, false) {
                self.status = format!("could not remove the display affinity: {e}");
            }
            println!("{}", self.affinity_line("live backdrop off"));
            if self.snap.monitor().is_none() {
                let monitor = self.monitor_now().ok_or("no monitor under the bubble")?;
                self.snap.grab(monitor)?;
            }
            self.refresh_backdrop("live backdrop switched off");
            self.status = "live backdrop off: snapshot mode, display affinity removed".into();
        }
        self.panel.window.request_redraw();
        Ok(())
    }

    fn start_live(&mut self, proxy: &EventLoopProxy<UserEvent>) -> Result<(), String> {
        self.live = None; // stops the previous session first
        let monitor = self.monitor_now().ok_or("no monitor under the bubble")?;
        let region = self.region_on(&monitor);
        let proxy = proxy.clone();
        let capture = Capture::start(monitor, region, self.settings.pause_capture, move || {
            let _ = proxy.send_event(UserEvent::CaptureReady);
        })?;
        println!(
            "live capture: monitor {}x{} at ({}, {}) | border hidden: {} | cursor hidden: {} | dirty regions: {}",
            monitor.w,
            monitor.h,
            monitor.x,
            monitor.y,
            capture.info.border_hidden,
            capture.info.cursor_hidden,
            capture.info.dirty_regions
        );
        self.live = Some(capture);
        Ok(())
    }

    /// Live mode: a new rect arrived.
    fn on_capture(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
        let Some(live) = &self.live else {
            return Ok(());
        };
        let Some(captured) = live.take() else {
            return Ok(());
        };
        let expected = self.region_on(&live.info.monitor);
        if captured.region != expected {
            // Stale: the bubble moved on and a fresh rect is on its way.
            live.recycle(captured.bgra);
            return Ok(());
        }
        let size = [captured.region.w, captured.region.h];
        self.install_backdrop(captured.bgra, size);
        if !self.shown {
            self.show_first_time();
        }
        self.snapshot_on_live_capture(el)
    }

    /// After a move or resize: read the new rect (snapshot) or point the capture at it
    /// (live), following the bubble to another monitor.
    fn follow_bubble(&mut self, proxy: &EventLoopProxy<UserEvent>) -> Result<(), String> {
        self.record_rect();
        if !self.shown {
            return Ok(());
        }
        let Some(monitor) = self.monitor_now() else {
            return Ok(());
        };
        if let Some(live) = &self.live {
            if live.info.monitor.handle == monitor.handle {
                live.set_region(self.region_on(&monitor));
                return Ok(());
            }
            return self.start_live(proxy);
        }
        if self.snap.monitor().map(|m| m.handle) != Some(monitor.handle) {
            // The bubble crossed to another monitor: that monitor needs its own snapshot.
            self.refresh_backdrop("monitor change");
        } else {
            self.read_snapshot_region(false);
        }
        Ok(())
    }

    // -------------------------------------------------------------------------------
    // Settings
    // -------------------------------------------------------------------------------

    /// Applies `self.settings` after any change (panel, wheel, load, reset).
    fn apply_settings(&mut self, proxy: &EventLoopProxy<UserEvent>) -> Result<(), String> {
        let size = self.settings.glass_size();
        if size != self.applied.glass_size {
            self.resize_bubble(size);
            self.applied.glass_size = size;
        }
        self.sync_bubble_size();
        self.bubble.scene.sync(&self.gfx, &self.settings);
        if self.settings.card != self.applied.card {
            self.applied.card = self.settings.card;
            self.restore_backdrop();
        }
        if self.settings.pause_capture != self.applied.paused {
            self.applied.paused = self.settings.pause_capture;
            if let Some(c) = &self.live {
                c.set_paused(self.settings.pause_capture);
            }
        }
        self.follow_bubble(proxy)?;
        self.bubble.window.request_redraw();
        self.panel.window.request_redraw();
        Ok(())
    }

    /// Resizes the window around its centre to hold a glass of `glass` pixels.
    fn resize_bubble(&mut self, glass: [u32; 2]) {
        let (cx, cy) = self.glass_centre();
        let size = PhysicalSize::new(glass[0] + 2 * STAGE_PX, glass[1] + 2 * STAGE_PX);
        self.bubble.window.set_outer_position(PhysicalPosition::new(
            cx - (size.width / 2) as i32,
            cy - (size.height / 2) as i32,
        ));
        let _ = self.bubble.window.request_inner_size(size);
    }

    fn run_action(
        &mut self,
        action: Action,
        proxy: &EventLoopProxy<UserEvent>,
    ) -> Result<(), String> {
        match action {
            Action::ResetAll => {
                self.settings = self.defaults.clone();
                self.status = "all settings reset to defaults".into();
                self.apply_settings(proxy)?;
            }
            Action::SaveSettings => {
                let path = settings::settings_path();
                self.status = match settings::save_file(&path, &self.settings) {
                    Ok(()) => format!("saved {}", path.display()),
                    Err(e) => e,
                };
            }
            Action::LoadSettings => {
                let path = settings::settings_path();
                match settings::load_file(&path, &self.defaults) {
                    Ok(s) => {
                        self.settings = s;
                        self.status = format!("loaded {}", path.display());
                        self.apply_settings(proxy)?;
                    }
                    Err(e) => self.status = e,
                }
            }
            Action::SaveFrame => {
                self.status = match self.save_frame() {
                    Ok(path) => format!("saved {}", path.display()),
                    Err(e) => e,
                };
            }
            Action::RefreshBackdrop => {
                self.refresh_backdrop("button");
            }
        }
        self.panel.window.request_redraw();
        Ok(())
    }

    /// The bubble composited over its backdrop, to `out/frame-<timestamp>.png`.
    fn save_frame(&self) -> Result<PathBuf, String> {
        let backdrop = self
            .backdrop
            .as_ref()
            .filter(|b| b.size == self.bubble.scene.size)
            .ok_or("no backdrop captured yet")?;
        let [w, h] = self.bubble.scene.size;
        let layer = gfx::render_offscreen(&self.gfx, &self.bubble.scene, &self.settings);
        let rgba = gfx::composite_over(&layer, &backdrop.bgra);
        let dir = settings::out_dir();
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = dir.join(format!("frame-{}.png", utc_stamp()));
        save_png(&path, &rgba, w, h)?;
        Ok(path)
    }

    // -------------------------------------------------------------------------------
    // Bubble window
    // -------------------------------------------------------------------------------

    fn bubble_event(
        &mut self,
        el: &ActiveEventLoop,
        proxy: &EventLoopProxy<UserEvent>,
        event: WindowEvent,
    ) -> Result<(), String> {
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && event.logical_key == Key::Named(NamedKey::Escape) =>
            {
                el.exit()
            }
            WindowEvent::Resized(_) => {
                self.sync_bubble_size();
                self.follow_bubble(proxy)?;
                self.bubble.window.request_redraw();
            }
            WindowEvent::Moved(_) => {
                self.follow_bubble(proxy)?;
                self.panel_stats_changed();
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed => {
                    if let (Some((cx, cy)), Ok(origin)) =
                        (win::cursor_pos(), self.bubble.window.outer_position())
                    {
                        self.bubble.drag = Some(Drag {
                            grab: (cx - origin.x, cy - origin.y),
                            moved: false,
                        });
                    }
                }
                ElementState::Released => {
                    if let Some(drag) = self.bubble.drag.take() {
                        self.end_drag(drag.moved);
                    }
                }
            },
            WindowEvent::CursorMoved { .. } => {
                if let (Some(drag), Some((cx, cy))) = (&mut self.bubble.drag, win::cursor_pos()) {
                    let target = PhysicalPosition::new(cx - drag.grab.0, cy - drag.grab.1);
                    if self.bubble.window.outer_position().ok() != Some(target) {
                        drag.moved = true;
                        self.bubble.window.set_outer_position(target);
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let notches = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => (p.y / 120.0) as f32,
                };
                self.wheel_resize(notches, proxy)?;
            }
            WindowEvent::RedrawRequested => {
                self.render_bubble();
            }
            _ => {}
        }
        Ok(())
    }

    /// Mouse wheel: 5 % per notch, both sizes and the corner radius together.
    fn wheel_resize(
        &mut self,
        notches: f32,
        proxy: &EventLoopProxy<UserEvent>,
    ) -> Result<(), String> {
        if notches == 0.0 {
            return Ok(());
        }
        let factor = 1.05f32.powf(notches);
        let g = &mut self.settings.glass;
        let clamp = |v: f32, lo: f32, hi: f32| v.clamp(lo, hi).round();
        let (w, h) = (
            clamp(g.size_px[0] * factor, 40.0, 1200.0),
            clamp(g.size_px[1] * factor, 24.0, 800.0),
        );
        if [w, h] == g.size_px {
            return Ok(());
        }
        let applied = w / g.size_px[0];
        g.size_px = [w, h];
        g.corner_radius_px = (g.corner_radius_px * applied).round().clamp(0.0, 400.0);
        self.apply_settings(proxy)
    }

    /// Draws and presents one bubble frame. `false` when nothing was presented (not shown yet,
    /// resize in flight, no backdrop, swap chain not ready).
    fn render_bubble(&mut self) -> bool {
        self.sync_bubble_size();
        let scene = &self.bubble.scene;
        if !self.shown
            || !scene.fits(&self.settings)
            || !(scene.has_backdrop() || self.settings.card != Card::Off)
        {
            // Not shown yet, resize in flight, or nothing captured yet: the next event redraws.
            if self.frame_log.is_some() {
                eprintln!(
                    "bubble render skipped: shown={} fits={} backdrop={} scene={:?} window={:?}",
                    self.shown,
                    scene.fits(&self.settings),
                    scene.has_backdrop(),
                    scene.size,
                    self.window_size()
                );
            }
            return false;
        }
        let surf = &self.bubble.surf;
        let frame = match surf.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                surf.reconfigure(&self.gfx.gpu.device);
                self.bubble.window.request_redraw();
                return false;
            }
            other => {
                // Occluded, timeout or a validation error: not presentable right now (for
                // instance just after the window was shown). One-shot retry, not a spin.
                if self.frame_log.is_some() {
                    eprintln!("bubble frame skipped: {}", surface_state(&other));
                }
                self.bubble_retry = Some(Instant::now() + Duration::from_millis(100));
                return false;
            }
        };
        self.bubble_retry = None;
        let started = Instant::now();
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let timer = &self.gfx.timer;
        let ts = timer.begin();
        let names = scene.pass_names(&self.settings);
        let (frame_gen, blur) = (scene.gen, names.contains(&"blur H"));
        let mut encoder = self
            .gfx
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        scene.encode(&mut encoder, &view, &self.settings, ts);
        if ts.is_some() {
            timer.resolve(&mut encoder, names.len());
        }
        self.gfx.gpu.queue.submit([encoder.finish()]);
        self.gfx.gpu.queue.present(frame);
        if ts.is_some() {
            timer.after_submit(names);
        }
        let _ = self.gfx.gpu.device.poll(wgpu::PollType::Poll);

        let now = Instant::now();
        let t = &mut self.timing;
        t.cpu_ms = started.elapsed().as_secs_f32() * 1000.0;
        if let Some(last) = t.last_render {
            let dt = (now - last).as_secs_f32();
            t.interval = dt * 1000.0;
            if dt < 0.25 && dt > 0.0 {
                let fps = 1.0 / dt;
                t.ema_fps = if t.ema_fps == 0.0 {
                    fps
                } else {
                    t.ema_fps * 0.8 + fps * 0.2
                };
            } else {
                t.ema_fps = 0.0;
            }
        }
        t.last_render = Some(now);
        t.renders += 1;
        let n = t.renders;
        if self.frame_log.is_some() {
            let rec = FrameRec {
                n,
                at: now,
                gen: frame_gen,
                blur,
                hides: win::HIDE_CALLS.load(std::sync::atomic::Ordering::SeqCst),
                cloaked: win::is_cloaked(&self.bubble.window),
                visible: win::is_visible(&self.bubble.window),
            };
            let keep_all = self.drop_test.is_some();
            if let Some(log) = self.frame_log.as_mut() {
                if !keep_all && log.len() >= 4096 {
                    log.clear(); // trace mode only: never grow without bound
                }
                log.push(rec);
            }
        }
        self.panel_stats_changed();
        self.snapshot_on_render();
        true
    }

    /// A number in the panel changed: redraw it, at most every `STATS_INTERVAL`, and once
    /// more shortly after the activity stops so it shows "idle".
    fn panel_stats_changed(&mut self) {
        let now = Instant::now();
        if self.panel_due.is_none() {
            self.panel_due = Some((self.last_panel_paint + STATS_INTERVAL).max(now));
        }
        self.idle_due = Some(now + IDLE_AFTER);
    }

    // -------------------------------------------------------------------------------
    // Control panel
    // -------------------------------------------------------------------------------

    fn panel_event(
        &mut self,
        el: &ActiveEventLoop,
        proxy: &EventLoopProxy<UserEvent>,
        event: WindowEvent,
    ) -> Result<(), String> {
        // egui-winit answers `RedrawRequested` with "repaint", which would redraw forever
        // (100 % CPU at idle). The draw itself is driven by our own requests only.
        if matches!(event, WindowEvent::RedrawRequested) {
            return self.render_panel(proxy);
        }
        let response = self.panel.state.on_window_event(&self.panel.window, &event);
        if response.repaint {
            self.panel.window.request_redraw();
        }
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(size) => {
                self.panel
                    .surf
                    .resize(&self.gfx.gpu.device, size.width, size.height);
                self.panel.window.request_redraw();
            }
            _ => {}
        }
        Ok(())
    }

    fn refresh_stats(&mut self) {
        let t = &self.timing;
        let active = t.last_render.is_some_and(|l| l.elapsed() < IDLE_AFTER);
        let (wx, wy) = self.window_pos();
        self.stats = PanelStats {
            fps: if active { t.ema_fps } else { 0.0 },
            interval_ms: t.interval,
            cpu_ms: t.cpu_ms,
            renders: t.renders,
            gpu: self.gfx.timer.latest(),
            capture: self.live.as_ref().map(|c| c.stats()),
            capture_info: self.live.as_ref().map(|c| c.info.clone()),
            live: self.live.is_some(),
            snapshot_age: self.snap.age(),
            refresh: self.refresh,
            hotkey: self.hotkey.clone(),
            affinity_bubble: win::display_affinity(&self.bubble.window),
            affinity_panel: win::display_affinity(&self.panel.window),
            glass_size: self.settings.glass_size(),
            window_size: self.window_size(),
            window_pos: (wx, wy),
            present: Some(self.present.clone()),
        };
    }

    fn render_panel(&mut self, proxy: &EventLoopProxy<UserEvent>) -> Result<(), String> {
        self.last_panel_paint = Instant::now();
        self.panel_due = None;
        self.refresh_stats();

        let raw = self.panel.state.take_egui_input(&self.panel.window);
        let mut out = None;
        let mut live = self.live.is_some();
        let full = {
            let (settings, defaults, stats, status) = (
                &mut self.settings,
                &self.defaults,
                &self.stats,
                self.status.as_str(),
            );
            self.panel.ctx.run_ui(raw, |ui| {
                out = Some(panel::show(
                    ui, settings, defaults, stats, status, &mut live,
                ));
            })
        };
        self.panel
            .state
            .handle_platform_output(&self.panel.window, full.platform_output);
        self.panel.repaint_at = full
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.repaint_delay)
            .filter(|d| *d < Duration::from_secs(3600))
            .map(|d| Instant::now() + d);

        let jobs = self
            .panel
            .ctx
            .tessellate(full.shapes, full.pixels_per_point);
        let device = &self.gfx.gpu.device;
        let queue = &self.gfx.gpu.queue;
        let mut textures = full.textures_delta;
        for (id, deltas) in textures.set.drain() {
            for delta in &deltas {
                self.panel.renderer.update_texture(device, queue, id, delta);
            }
        }
        let surf = &self.panel.surf;
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [surf.config.width, surf.config.height],
            pixels_per_point: full.pixels_per_point,
        };
        match surf.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                let view = frame
                    .texture
                    .create_view(&wgpu::TextureViewDescriptor::default());
                let mut encoder =
                    device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                let extra =
                    self.panel
                        .renderer
                        .update_buffers(device, queue, &mut encoder, &jobs, &screen);
                {
                    let mut pass = encoder
                        .begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("egui"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: &view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(wgpu::Color {
                                        r: 0.1,
                                        g: 0.1,
                                        b: 0.1,
                                        a: 1.0,
                                    }),
                                    store: wgpu::StoreOp::Store,
                                },
                            })],
                            depth_stencil_attachment: None,
                            timestamp_writes: None,
                            occlusion_query_set: None,
                            multiview_mask: None,
                        })
                        .forget_lifetime();
                    self.panel.renderer.render(&mut pass, &jobs, &screen);
                }
                queue.submit(extra.into_iter().chain([encoder.finish()]));
                queue.present(frame);
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                surf.reconfigure(device);
                self.panel.window.request_redraw();
            }
            _ => {}
        }
        for id in textures.free.drain() {
            self.panel.renderer.free_texture(&id);
        }

        if let Some(out) = out {
            if out.changed {
                self.apply_settings(proxy)?;
            }
            if live != self.live.is_some() {
                self.set_live(live, proxy)?;
            }
            for action in out.actions {
                self.run_action(action, proxy)?;
            }
        }
        Ok(())
    }

    /// Timers for the panel and the snapshot test; returns when to wake next (`None` =
    /// sleep until an event). One-shot deadlines only: nothing here polls.
    fn schedule(
        &mut self,
        el: &ActiveEventLoop,
        proxy: &EventLoopProxy<UserEvent>,
    ) -> Option<Instant> {
        let now = Instant::now();
        let mut wake: Option<Instant> = None;
        let mut soonest = |t: Instant| wake = Some(wake.map_or(t, |w| w.min(t)));

        if let Some(t) = self.panel.repaint_at {
            if t <= now {
                self.panel.repaint_at = None;
                self.panel.window.request_redraw();
            } else {
                soonest(t);
            }
        }
        for slot in [&mut self.panel_due, &mut self.idle_due] {
            if let Some(t) = *slot {
                if t <= now {
                    *slot = None;
                    self.panel.window.request_redraw();
                } else {
                    soonest(t);
                }
            }
        }
        if let Some(t) = self.initial_due {
            if t <= now {
                self.initial_due = None;
                if let Err(e) = self.initial_snapshot() {
                    eprintln!("error: {e}");
                    self.failure_exit(el, e);
                }
            } else {
                soonest(t);
            }
        }
        if let Some(t) = self.bubble_retry {
            if t <= now {
                self.bubble_retry = None;
                self.bubble.window.request_redraw();
            } else {
                soonest(t);
            }
        }
        if let Some(t) = self.snapshot_wake(el, proxy) {
            soonest(t);
        }
        if let Some(t) = self.drop_test_wake(el) {
            soonest(t);
        }
        wake
    }
}

// ---------------------------------------------------------------------------------------
// Snapshot self-test (`--snapshot`)
// ---------------------------------------------------------------------------------------

/// Default mode: the baseline is the first backdrop, grabbed before the bubble was ever on
/// screen. The bubble is shown and rendered twice, then the refresh path (hide, grab, show) is
/// run several times with each hide method; every refreshed backdrop must equal the baseline
/// (bubble absent), a control grab with the bubble visible must not (the test can see it),
/// and the display affinity of both windows must be `WDA_NONE`.
///
/// `--live`: the older flow. Baseline with the bubble hidden, show it, restart the live
/// capture, and require the same.
struct Snapshot {
    path: PathBuf,
    live_flow: bool,
    phase: SnapPhase,
    baseline: Option<Backdrop>,
    renders_after_show: u32,
    started: Instant,
}

#[derive(PartialEq, Eq)]
enum SnapPhase {
    /// Shown, waiting for two rendered frames and the DWM to settle.
    Rendering {
        settle_until: Option<Instant>,
    },
    /// Live flow: capture restarted, waiting for its first frame.
    Final,
    Done,
}

const SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(40);
static SNAPSHOT_FAILED: AtomicBool = AtomicBool::new(false);

impl Snapshot {
    fn new(path: PathBuf, live_flow: bool) -> Self {
        Self {
            path,
            live_flow,
            phase: SnapPhase::Rendering { settle_until: None },
            baseline: None,
            renders_after_show: 0,
            started: Instant::now(),
        }
    }
}

fn fail_snapshot() {
    SNAPSHOT_FAILED.store(true, std::sync::atomic::Ordering::SeqCst);
}

impl Running {
    /// Live flow: a rect arrived. In the final phase this is the proof frame.
    fn snapshot_on_live_capture(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
        let Some(snap) = self.snapshot.as_mut() else {
            return Ok(());
        };
        if snap.live_flow && snap.phase == SnapPhase::Final {
            let result = self.finish_snapshot_live();
            if let Some(snap) = self.snapshot.as_mut() {
                snap.phase = SnapPhase::Done;
            }
            result?;
            el.exit();
        }
        Ok(())
    }

    fn snapshot_on_render(&mut self) {
        if let Some(snap) = self.snapshot.as_mut() {
            if let SnapPhase::Rendering { settle_until } = &mut snap.phase {
                snap.renders_after_show += 1;
                if snap.renders_after_show >= 2 && settle_until.is_none() {
                    *settle_until = Some(Instant::now() + Duration::from_millis(600));
                } else if snap.renders_after_show < 2 {
                    // An idle bubble draws once; the self-test wants two real frames.
                    self.bubble.window.request_redraw();
                }
            }
        }
    }

    /// Deadline handling for the self-test: run the proof once the bubble has been on screen
    /// for a moment, and give up after the timeout.
    fn snapshot_wake(
        &mut self,
        el: &ActiveEventLoop,
        proxy: &EventLoopProxy<UserEvent>,
    ) -> Option<Instant> {
        let snap = self.snapshot.as_mut()?;
        let now = Instant::now();
        let deadline = snap.started + SNAPSHOT_TIMEOUT;
        if snap.phase != SnapPhase::Done && now > deadline {
            eprintln!("snapshot failed: timed out (no backdrop or no rendered frames)");
            fail_snapshot();
            el.exit();
            return None;
        }
        match snap.phase {
            SnapPhase::Rendering {
                settle_until: Some(t),
            } if t <= now => {
                if snap.live_flow {
                    // A fresh live session delivers a new first frame, with the bubble visible.
                    snap.phase = SnapPhase::Final;
                    if let Err(e) = self.start_live(proxy) {
                        eprintln!("snapshot failed: {e}");
                        fail_snapshot();
                        el.exit();
                    }
                } else {
                    snap.phase = SnapPhase::Done;
                    if let Err(e) = self.finish_snapshot_frozen() {
                        eprintln!("snapshot failed: {e}");
                        fail_snapshot();
                    }
                    el.exit();
                }
                Some(deadline)
            }
            SnapPhase::Rendering {
                settle_until: Some(t),
            } => Some(t.min(deadline)),
            SnapPhase::Done => None,
            _ => Some(deadline),
        }
    }

    /// The window rect inside the backdrop that holds the glass itself.
    fn glass_rect(&self) -> (u32, u32, u32, u32) {
        let g = self.settings.glass_size();
        (STAGE_PX, STAGE_PX, g[0], g[1])
    }

    fn snapshot_baseline(&self) -> Result<Backdrop, String> {
        let b = self
            .snapshot
            .as_ref()
            .and_then(|s| s.baseline.as_ref())
            .ok_or("no baseline backdrop")?;
        Ok(Backdrop {
            bgra: b.bgra.clone(),
            size: b.size,
        })
    }

    /// Draws the bubble as a solid magenta window and puts a frame of it on the screen, so
    /// that a grab containing the bubble is full of magenta. The look of the desktop does not
    /// matter, which makes the check immune to a moving desktop (video, game, animations).
    fn show_probe(&mut self, on: bool) {
        self.settings.card = if on { Card::Probe } else { Card::Off };
        self.applied.card = self.settings.card;
        self.restore_backdrop();
        self.bubble.scene.sync(&self.gfx, &self.settings);
        self.render_bubble();
        // Let DWM compose the new frame before anyone grabs the screen.
        win::dwm_flush();
        win::dwm_flush();
    }

    /// Default-mode proof, see `Snapshot`.
    fn finish_snapshot_frozen(&mut self) -> Result<(), String> {
        let path = self.snapshot.as_ref().ok_or("no snapshot")?.path.clone();
        let first = self.snapshot_baseline()?; // the startup grab, taken before the bubble was ever shown
        let [w, h] = first.size;
        let whole = (0, 0, w, h);
        let pct = |f: f64| f * 100.0;

        // 1. No display affinity anywhere.
        println!("{}", self.affinity_line("snapshot test, bubble visible"));
        let none = |w: &Window| win::display_affinity(w).starts_with("WDA_NONE");
        let affinity_ok = none(&self.bubble.window) && none(&self.panel.window);
        println!(
            "affinity check: {}",
            if affinity_ok {
                "PASS (WDA_NONE on both windows)"
            } else {
                "FAIL"
            }
        );
        if !affinity_ok {
            fail_snapshot();
        }

        // 2. The startup grab was taken before the bubble was ever shown.
        println!(
            "startup grab (bubble never shown): {:.4} % magenta (expected 0)",
            pct(magenta_fraction(&first.bgra, w, whole))
        );

        // 3. Control: with the probe on screen and the bubble NOT hidden, a grab must be
        //    full of magenta, or nothing below proves anything.
        self.show_probe(true);
        let monitor = self.monitor_now().ok_or("no monitor")?;
        self.snap.grab(monitor)?;
        let region = self.region_on(&monitor);
        let control = self
            .snap
            .read(region, Vec::new())
            .ok_or("control read failed")?;
        let seen = magenta_fraction(&control, region.w, (0, 0, region.w, region.h));
        // The glass replaces the probe inside its shape; the rest of the window (about half) is magenta.
        let control_ok = seen > 0.4;
        println!(
            "control grab (probe on screen, bubble not hidden), window {}x{}: {:.2} % of the window is magenta (the part outside the glass shape) -> {}",
            region.w,
            region.h,
            pct(seen),
            if control_ok {
                "the bubble is on screen and the test can see it"
            } else {
                "FAIL: the test cannot see the bubble"
            }
        );
        if !control_ok {
            fail_snapshot();
        }

        // 4. The refresh path with each hide method: the grabbed backdrop must hold no magenta.
        let default_method = self.hide_method;
        let mut default_clean = true;
        for method in [HideMethod::Cloak, HideMethod::Hide] {
            self.hide_method = method;
            let mut hidden = Vec::new();
            let mut worst = 0.0f64;
            for _ in 0..self.refresh_runs {
                let Some(duration) = self.refresh_backdrop("self-test") else {
                    return Err("refresh_backdrop did not run".into());
                };
                hidden.push(ms(duration));
                let b = self.backdrop.as_ref().ok_or("no backdrop after refresh")?;
                worst = worst.max(magenta_fraction(&b.bgra, b.size[0], whole));
            }
            let clean = worst < 0.001;
            if method == default_method && !clean {
                default_clean = false;
            }
            let min = hidden.iter().copied().fold(f64::MAX, f64::min);
            let max = hidden.iter().copied().fold(0.0, f64::max);
            let avg = hidden.iter().sum::<f64>() / hidden.len() as f64;
            println!(
                "refresh with {} ({} DwmFlush), {} runs: bubble hidden min {min:.1} / avg {avg:.1} / max {max:.1} ms; worst magenta in the grabbed backdrop {:.4} % -> {}",
                method.name(),
                self.flushes,
                self.refresh_runs,
                pct(worst),
                if clean {
                    "bubble absent"
                } else {
                    "BUBBLE PRESENT in the grabbed backdrop"
                }
            );
        }
        self.hide_method = default_method;
        if default_clean {
            println!(
                "refresh check: PASS (default method '{}' gives a bubble-free backdrop)",
                default_method.name()
            );
        } else {
            println!(
                "refresh check: FAIL (default method '{}' left the bubble in the backdrop)",
                default_method.name()
            );
            fail_snapshot();
        }

        // 5. What a drag costs per move: the rect read out of the snapshot.
        let monitor = self.monitor_now().ok_or("no monitor")?;
        let region = self.region_on(&monitor);
        let reads = 50u32;
        let started = Instant::now();
        let mut spare = Vec::new();
        for _ in 0..reads {
            spare = self
                .snap
                .read(region, spare)
                .ok_or("snapshot read failed")?;
        }
        println!(
            "snapshot region read (the cost of one drag move, window {}x{}): {:.3} ms average over {reads} reads",
            region.w,
            region.h,
            ms(started.elapsed()) / f64::from(reads)
        );

        // 6. Back to the real look: probe off, one more refresh, render the bubble over it.
        self.show_probe(false);
        self.refresh_backdrop("self-test, final");
        println!("{}", self.affinity_line("snapshot test, after refreshes"));
        let fin = self.backdrop.as_ref().ok_or("no final backdrop")?;
        let fin = Backdrop {
            bgra: fin.bgra.clone(),
            size: fin.size,
        };
        self.write_snapshot_files(&path, &first, &fin)
    }
    /// `--live` proof: the live capture, taken with the bubble on screen and excluded, equals
    /// the baseline.
    fn finish_snapshot_live(&mut self) -> Result<(), String> {
        let path = self.snapshot.as_ref().ok_or("no snapshot")?.path.clone();
        let baseline = self.snapshot_baseline()?;
        let fin = self.backdrop.as_ref().ok_or("no final capture")?;
        let fin = Backdrop {
            bgra: fin.bgra.clone(),
            size: fin.size,
        };
        let [w, h] = fin.size;
        if baseline.size != fin.size {
            return Err("baseline and final capture differ in size".into());
        }
        println!("{}", self.affinity_line("snapshot test, live"));
        let inside = diff_stats(&baseline.bgra, &fin.bgra, w, self.glass_rect());
        let whole = diff_stats(&baseline.bgra, &fin.bgra, w, (0, 0, w, h));
        let exclusion_on = !self.no_exclude;
        let absent = inside.changed_fraction < 0.002;
        let verdict = match (exclusion_on, absent) {
            (true, true) => "PASS (bubble absent from the capture)",
            (true, false) => "FAIL (bubble present in the capture although excluded)",
            (false, false) => "bubble present in the capture, as expected with --no-exclude",
            (false, true) => "UNEXPECTED: --no-exclude but the bubble is absent",
        };
        println!(
            "exclusion check: baseline (bubble hidden) vs live capture (bubble shown): inside glass rect {} of {} px differ by > 8 levels ({:.4} %), max diff {}; whole window {:.4} %",
            inside.changed, inside.total, inside.changed_fraction * 100.0, inside.max, whole.changed_fraction * 100.0
        );
        println!("exclusion check: {verdict}");
        if exclusion_on && !absent {
            fail_snapshot();
        }
        if let Some(c) = &self.live {
            let s = c.stats();
            println!(
                "live capture cost: last {:.3} ms, avg {:.3} ms, max {:.3} ms; frame age at publish {:.2} ms; frames {} seen / {} copied / {} published / {} re-reads",
                ms(s.last_copy),
                ms(s.avg_copy),
                ms(s.max_copy),
                ms(s.last_age),
                s.frames_seen,
                s.frames_copied,
                s.published,
                s.rereads
            );
        }
        // The checkbox path: unchecking removes the affinity at once and goes back to the
        // snapshot backdrop; checking sets it again.
        let proxy = self.proxy.clone();
        self.set_live(false, &proxy)?;
        println!("{}", self.affinity_line("live backdrop unchecked"));
        let off_ok = win::display_affinity(&self.bubble.window).starts_with("WDA_NONE")
            && self.live.is_none();
        println!(
            "live toggle off: {}",
            if off_ok {
                "PASS (WDA_NONE right away, live session stopped, snapshot backdrop in use)"
            } else {
                "FAIL"
            }
        );
        self.set_live(true, &proxy)?;
        println!("{}", self.affinity_line("live backdrop checked again"));
        let on_ok = win::display_affinity(&self.bubble.window)
            .starts_with("WDA_EXCLUDEFROMCAPTURE")
            && self.live.is_some();
        println!(
            "live toggle on: {}",
            if on_ok || self.no_exclude {
                "PASS (affinity set, live session running)"
            } else {
                "FAIL"
            }
        );
        self.set_live(false, &proxy)?;
        println!(
            "{}",
            self.affinity_line("live backdrop unchecked at the end")
        );
        if !off_ok || !(on_ok || self.no_exclude) {
            fail_snapshot();
        }
        self.write_snapshot_files(&path, &baseline, &fin)
    }

    /// Renders the bubble offscreen over `fin` and writes the composite plus the raw
    /// backdrops and the layer.
    fn write_snapshot_files(
        &mut self,
        path: &Path,
        baseline: &Backdrop,
        fin: &Backdrop,
    ) -> Result<(), String> {
        let [w, h] = fin.size;
        self.sync_bubble_size();
        self.bubble.scene.upload(&self.gfx, &fin.bgra);
        self.bubble.scene.sync(&self.gfx, &self.settings);
        let layer = gfx::render_offscreen(&self.gfx, &self.bubble.scene, &self.settings);
        let composite = gfx::composite_over(&layer, &fin.bgra);
        let (t, p, o) = layer_coverage(&layer);
        println!(
            "snapshot: window {w}x{h}, glass {}x{}, corner radius {}",
            self.settings.glass_size()[0],
            self.settings.glass_size()[1],
            self.settings.glass.corner_radius_px
        );
        println!(
            "snapshot: glass layer: {t} transparent, {p} partial, {o} opaque pixels (window {})",
            w * h
        );

        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let side = |suffix: &str| -> PathBuf {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("snapshot");
            path.with_file_name(format!("{stem}-{suffix}.png"))
        };
        save_png(path, &composite, w, h)?;
        save_png(
            &side("captured"),
            &gfx::bgra_to_rgba_opaque(&fin.bgra),
            w,
            h,
        )?;
        save_png(
            &side("baseline"),
            &gfx::bgra_to_rgba_opaque(&baseline.bgra),
            w,
            h,
        )?;
        save_png(&side("layer"), &unpremultiply(&layer), w, h)?;
        for p in [
            path.to_path_buf(),
            side("captured"),
            side("baseline"),
            side("layer"),
        ] {
            println!("snapshot: wrote {}", abs(&p).display());
        }
        let times = self.gfx.timer.latest();
        if !times.is_empty() {
            let parts: Vec<String> = times
                .iter()
                .map(|(n, t)| format!("{n} {t:.1} us"))
                .collect();
            println!("gpu: {}", parts.join(", "));
        }
        println!(
            "render: last frame CPU {:.2} ms (encode, submit, present), {} frames drawn",
            self.timing.cpu_ms, self.timing.renders
        );
        let errors = self.gfx.gpu.error_count();
        println!("wgpu validation errors: {errors}");
        if errors > 0 {
            fail_snapshot();
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------
// Drop self-test (`--drop-test`)
// ---------------------------------------------------------------------------------------

/// Simulated drops: the bubble is moved a few steps (the real `Moved` handling runs: read the
/// rect, redraw), held still or released at once, and dropped through the same `end_drag` the
/// mouse release calls. The bubble is drawn solid magenta around its glass (the probe), so
/// two independent witnesses can see it:
///
/// * the **cache**: the whole snapshot is read back after every drop and must hold no more
///   magenta than the desktop did before the test (a bubble pixel in the cache would show);
/// * a **frame watcher**: a capture session that reads probe pixels of every frame the
///   compositor produces. A frame without magenta at the bubble's corners is a frame in which
///   the bubble was not on screen. That is what the owner sees as a flicker, measured without
///   trusting the app's own bookkeeping.
///
/// Per presented bubble frame the test also logs the backdrop generation the texture held, whether
/// the blur passes were in the frame, and whether the bubble was cloaked or hidden.
struct DropTest {
    runs: usize,
    style: DropStyle,
    run: usize,
    phase: DropPhase,
    due: Instant,
    started: Instant,
    watcher: Option<FrameWatcher>,
    probes: Arc<Mutex<Vec<(i32, i32)>>>,
    rng: u64,
    /// Magenta pixels in the whole snapshot before the test drew anything (the desktop's own).
    baseline_magenta: usize,
    /// Pixels in the snapshot (the monitor).
    cache_px: usize,
    from: (i32, i32),
    to: (i32, i32),
    // The run in progress.
    t_drop: Option<(Instant, i64)>,
    hides_before: u64,
    gen_before: u64,
    log_from: usize,
    results: Vec<DropRun>,
}

enum DropPhase {
    WaitShown,
    Moving(u32),
    Holding,
    Settling,
    Done,
}

struct DropRun {
    held: bool,
    hides: u64,
    frames: usize,
    gens: Vec<u64>,
    blur_all: bool,
    shown_always: bool,
    /// Backdrop generation the drop installed.
    new_gen: u64,
    /// Frames drawn after the install that still held an older backdrop.
    stale: usize,
    /// Install until the first frame drawn after it.
    first_frame_ms: Option<f64>,
    magenta: usize,
    gap: Option<Gap>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Gap {
    /// Frames the compositor made without the bubble in them.
    missing: usize,
    /// First frame without the bubble until the first frame with it again, ms.
    ms: f64,
    returned: bool,
}

/// Frames of the watcher between `from` and `to` (100 ns), and how long the bubble was missing.
fn analyse_gap(frames: &[WatchFrame], from: i64, to: i64) -> Gap {
    let inside: Vec<&WatchFrame> = frames
        .iter()
        .filter(|f| f.time >= from && f.time <= to)
        .collect();
    let missing = inside.iter().filter(|f| !f.seen).count();
    let Some(first) = inside.iter().position(|f| !f.seen) else {
        return Gap {
            missing: 0,
            ms: 0.0,
            returned: true,
        };
    };
    let lost = inside[first].time;
    match inside[first..].iter().find(|f| f.seen) {
        Some(back) => Gap {
            missing,
            ms: (back.time - lost) as f64 / 10_000.0,
            returned: true,
        },
        None => Gap {
            missing,
            ms: (to - lost) as f64 / 10_000.0,
            returned: false,
        },
    }
}

const DROP_SETTLE: Duration = Duration::from_millis(250);
const DROP_HOLD: Duration = Duration::from_millis(60);
const DROP_HOLD_SHORT: Duration = Duration::from_millis(2);
const DROP_MOVE_STEPS: u32 = 6;
const DROP_MOVE_EVERY: Duration = Duration::from_millis(8);
const DROP_TEST_TIMEOUT: Duration = Duration::from_secs(180);

impl DropTest {
    fn new(runs: usize, style: DropStyle) -> Self {
        Self {
            runs,
            style,
            run: 0,
            phase: DropPhase::WaitShown,
            due: Instant::now(),
            started: Instant::now(),
            watcher: None,
            probes: Arc::new(Mutex::new(Vec::new())),
            rng: 0x2545_f491_4f6c_dd1d,
            baseline_magenta: 0,
            cache_px: 0,
            from: (0, 0),
            to: (0, 0),
            t_drop: None,
            hides_before: 0,
            gen_before: 0,
            log_from: 0,
            results: Vec::new(),
        }
    }

    /// Even runs hold the bubble still for 60 ms before the drop (the frame watcher judges
    /// those); odd runs release 2 ms after the last move (the cache judges those, the way a
    /// drop right after a fast drag looks).
    fn held(&self) -> bool {
        self.run.is_multiple_of(2)
    }

    fn next_rand(&mut self, range: i32) -> i32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng % (2 * range as u64 + 1)) as i32 - range
    }
}

fn count_magenta(bgra: &[u8]) -> usize {
    bgra.as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[2] > 240 && p[1] < 16 && p[0] > 240)
        .count()
}

/// Bounding box `(left, top, right, bottom)` of the magenta pixels of a `width`-wide BGRA image.
fn magenta_bbox(bgra: &[u8], width: u32) -> Option<win::Edges> {
    let mut bbox: Option<win::Edges> = None;
    for (i, p) in bgra.as_chunks::<4>().0.iter().enumerate() {
        if p[2] > 240 && p[1] < 16 && p[0] > 240 {
            let (x, y) = ((i as u32 % width) as i32, (i as u32 / width) as i32);
            bbox = Some(match bbox {
                None => (x, y, x + 1, y + 1),
                Some(b) => (b.0.min(x), b.1.min(y), b.2.max(x + 1), b.3.max(y + 1)),
            });
        }
    }
    bbox
}

impl Running {
    fn drop_test_wake(&mut self, el: &ActiveEventLoop) -> Option<Instant> {
        let (due, started, done) = {
            let t = self.drop_test.as_ref()?;
            (t.due, t.started, matches!(t.phase, DropPhase::Done))
        };
        if done {
            return None;
        }
        let now = Instant::now();
        if now.duration_since(started) > DROP_TEST_TIMEOUT {
            eprintln!("drop test failed: timed out");
            fail_snapshot();
            el.exit();
            return None;
        }
        if now < due {
            return Some(due);
        }
        let mut t = self.drop_test.take()?;
        let next = match self.drop_test_step(&mut t, el) {
            Ok(next) => next,
            Err(e) => {
                eprintln!("drop test failed: {e}");
                fail_snapshot();
                t.phase = DropPhase::Done;
                el.exit();
                None
            }
        };
        self.drop_test = Some(t);
        next
    }

    fn drop_test_probes(&self, t: &DropTest) {
        let Some(m) = self.monitor_now() else {
            return;
        };
        let (x, y) = self.window_pos();
        let [w, h] = self.window_size();
        let (x, y, w, h) = (x - m.x, y - m.y, w as i32, h as i32);
        *t.probes.lock().unwrap_or_else(|p| p.into_inner()) = vec![
            (x + 6, y + 6),
            (x + w - 7, y + 6),
            (x + 6, y + h - 7),
            (x + w - 7, y + h - 7),
        ];
    }

    fn start_drop_run(&mut self, t: &mut DropTest) -> Result<(), String> {
        let m = self.monitor_now().ok_or("no monitor")?;
        let [w, h] = self.window_size();
        let (cx, cy) = (m.x + (m.w / 2) as i32, m.y + (m.h / 2) as i32);
        let (dx, dy) = (t.next_rand(320), t.next_rand(200));
        t.from = self
            .bubble
            .window
            .outer_position()
            .map(|p| (p.x, p.y))
            .unwrap_or((0, 0));
        t.to = (cx + dx - (w / 2) as i32, cy + dy - (h / 2) as i32);
        t.phase = DropPhase::Moving(0);
        t.due = Instant::now();
        Ok(())
    }

    fn drop_test_step(
        &mut self,
        t: &mut DropTest,
        el: &ActiveEventLoop,
    ) -> Result<Option<Instant>, String> {
        let now = Instant::now();
        match t.phase {
            DropPhase::WaitShown => {
                if !self.shown || self.snap.monitor().is_none() {
                    t.due = now + Duration::from_millis(50);
                    return Ok(Some(t.due));
                }
                println!("{}", self.affinity_line("drop test, start"));
                // The startup grab was taken before the bubble was ever on screen.
                let (clean, _) = self.snap.read_all().ok_or("no snapshot to read")?;
                t.baseline_magenta = count_magenta(&clean);
                t.cache_px = clean.len() / 4;
                println!(
                    "drop test: style {:?}, {} drops; cache magenta before the test: {} px ({:.4} %)",
                    t.style,
                    t.runs,
                    t.baseline_magenta,
                    100.0 * t.baseline_magenta as f64 / t.cache_px.max(1) as f64
                );
                self.show_probe(true);
                let monitor = self.monitor_now().ok_or("no monitor")?;
                self.drop_test_probes(t);
                match FrameWatcher::start(monitor, t.probes.clone()) {
                    Ok(w) => t.watcher = Some(w),
                    Err(e) => println!("drop test: frame watcher unavailable ({e}); no gap numbers"),
                }
                self.start_drop_run(t)?;
                Ok(Some(t.due))
            }
            DropPhase::Moving(step) if step < DROP_MOVE_STEPS => {
                let f = f64::from(step + 1) / f64::from(DROP_MOVE_STEPS);
                let lerp = |a: i32, b: i32| (f64::from(a) + f64::from(b - a) * f).round() as i32;
                self.bubble.drag = Some(Drag {
                    grab: (0, 0),
                    moved: true,
                });
                self.bubble
                    .window
                    .set_outer_position(PhysicalPosition::new(
                        lerp(t.from.0, t.to.0),
                        lerp(t.from.1, t.to.1),
                    ));
                t.phase = DropPhase::Moving(step + 1);
                t.due = now + DROP_MOVE_EVERY;
                Ok(Some(t.due))
            }
            DropPhase::Moving(_) => {
                self.drop_test_probes(t);
                t.phase = DropPhase::Holding;
                t.due = now
                    + if t.held() {
                        DROP_HOLD
                    } else {
                        DROP_HOLD_SHORT
                    };
                Ok(Some(t.due))
            }
            DropPhase::Holding => {
                t.t_drop = Some((now, win::qpc_100ns()));
                t.hides_before = win::HIDE_CALLS.load(std::sync::atomic::Ordering::SeqCst);
                t.gen_before = self.backdrop_gen;
                t.log_from = self.frame_log.as_ref().map_or(0, Vec::len);
                // Exactly what a mouse release does.
                let drag = self.bubble.drag.take();
                self.end_drag(drag.is_some_and(|d| d.moved));
                t.phase = DropPhase::Settling;
                t.due = now + DROP_SETTLE;
                Ok(Some(t.due))
            }
            DropPhase::Settling => {
                self.collect_drop_run(t)?;
                t.run += 1;
                if t.run < t.runs {
                    self.start_drop_run(t)?;
                    Ok(Some(t.due))
                } else {
                    t.phase = DropPhase::Done;
                    self.finish_drop_test(t);
                    el.exit();
                    Ok(None)
                }
            }
            DropPhase::Done => Ok(None),
        }
    }

    fn collect_drop_run(&mut self, t: &mut DropTest) -> Result<(), String> {
        let (t0, q0) = t.t_drop.ok_or("no drop time")?;
        let log = self.frame_log.as_ref().ok_or("no frame log")?;
        let frames = &log[t.log_from.min(log.len())..];
        let new_gen = self.backdrop_gen;
        let after: Vec<&FrameRec> = frames
            .iter()
            .filter(|f| f.at >= self.last_install)
            .collect();
        let stale = after.iter().filter(|f| f.gen != new_gen).count();
        let first_frame_ms = after
            .first()
            .map(|f| ms(f.at.duration_since(self.last_install)));

        let hides = win::HIDE_CALLS.load(std::sync::atomic::Ordering::SeqCst) - t.hides_before;
        let (all, (cache_w, _)) = self.snap.read_all().ok_or("no snapshot to read")?;
        let magenta = count_magenta(&all);
        if magenta > t.baseline_magenta {
            // Where is it? Inside the bubble's rect it would be bubble pixels.
            let m = self.monitor_now().ok_or("no monitor")?;
            let rect = win::window_rect(&self.bubble.window).map(|r| {
                (r.0 - m.x, r.1 - m.y, r.2 - m.x, r.3 - m.y)
            });
            println!(
                "    magenta in the cache: {} px (desktop's own before: {}), bounding box {:?}, bubble window rect {:?}",
                magenta,
                t.baseline_magenta,
                magenta_bbox(&all, cache_w),
                rect
            );
        }
        let gap = t.watcher.as_ref().filter(|_| t.held()).map(|w| {
            analyse_gap(&w.frames(), q0 - 300_000, q0 + 3_000_000)
        });
        let run = DropRun {
            held: t.held(),
            hides,
            frames: frames.len(),
            gens: frames.iter().map(|f| f.gen).collect(),
            blur_all: frames.iter().all(|f| f.blur),
            shown_always: frames.iter().all(|f| !f.cloaked && f.visible),
            new_gen,
            stale,
            first_frame_ms,
            magenta,
            gap,
        };
        let pct = 100.0 * magenta as f64 / (all.len() / 4).max(1) as f64;
        println!(
            "run {:02} {}: hide/cloak calls {}, frames {} gens {:?} (installed {}), blur in all {}, never cloaked/hidden {}, stale after install {}, install->frame {}, cache magenta {:.4} %{}",
            t.run + 1,
            if run.held { "hold   " } else { "release" },
            run.hides,
            run.frames,
            run.gens,
            run.new_gen,
            yes_no(run.blur_all),
            yes_no(run.shown_always),
            run.stale,
            run.first_frame_ms
                .map_or("none".to_string(), |v| format!("{v:.1} ms")),
            pct,
            match run.gap {
                Some(g) => format!(
                    ", watcher: {} frame(s) without the bubble, gap {:.1} ms{}",
                    g.missing,
                    g.ms,
                    if g.returned { "" } else { " (never came back!)" }
                ),
                None => String::new(),
            }
        );
        // The full per-frame table for the first two runs, and for any run that looks wrong.
        let suspicious = !run.blur_all
            || !run.shown_always
            || run.stale > 0
            || magenta > t.baseline_magenta
            || (t.style == DropStyle::Around && (run.hides > 0 || run.gap.is_some_and(|g| g.missing > 0)));
        if t.run < 2 || suspicious {
            for f in frames {
                let rel = if f.at >= t0 {
                    ms(f.at.duration_since(t0))
                } else {
                    -ms(t0.duration_since(f.at))
                };
                println!(
                    "    {:+7.1} ms after the drop: frame #{} backdrop_gen={} blur={} cloaked={} visible={} hide_calls_so_far={}",
                    rel,
                    f.n,
                    f.gen,
                    yes_no(f.blur),
                    yes_no(f.cloaked),
                    yes_no(f.visible),
                    f.hides
                );
            }
        }
        t.results.push(run);
        Ok(())
    }

    fn finish_drop_test(&mut self, t: &DropTest) {
        let r = &t.results;
        let n = r.len();
        println!("---- drop test summary: style {:?}, {n} drops ----", t.style);
        println!("{}", self.affinity_line("drop test, end"));
        let wda = |w: &Window| win::display_affinity(w).starts_with("WDA_NONE");
        let affinity_ok = wda(&self.bubble.window) && wda(&self.panel.window);
        let hides: u64 = r.iter().map(|x| x.hides).sum();
        let frames: usize = r.iter().map(|x| x.frames).sum();
        let blur_ok = r.iter().all(|x| x.blur_all);
        let shown_ok = r.iter().all(|x| x.shown_always);
        let stale: usize = r.iter().map(|x| x.stale).sum();
        let no_frame = r.iter().filter(|x| x.first_frame_ms.is_none()).count();
        let worst_magenta = r.iter().map(|x| x.magenta).max().unwrap_or(0);
        let cache_ok = worst_magenta <= t.baseline_magenta;
        let first: Vec<f64> = r.iter().filter_map(|x| x.first_frame_ms).collect();
        let gaps: Vec<Gap> = r.iter().filter_map(|x| x.gap).collect();
        println!("hide/cloak calls during the drops: {hides} (a flicker-free drop needs 0)");
        println!(
            "bubble frames presented around the drops: {frames}; blur passes in every one: {}; never cloaked or hidden: {}",
            yes_no(blur_ok),
            yes_no(shown_ok)
        );
        println!(
            "frames drawn after the new backdrop was installed that still held an older one: {stale}; drops with no frame drawn after the install: {no_frame}"
        );
        if !first.is_empty() {
            println!(
                "install -> first presented frame: min {:.1} / avg {:.1} / max {:.1} ms",
                first.iter().copied().fold(f64::MAX, f64::min),
                first.iter().sum::<f64>() / first.len() as f64,
                first.iter().copied().fold(0.0, f64::max)
            );
        }
        let pct = |n: usize| 100.0 * n as f64 / t.cache_px.max(1) as f64;
        println!(
            "cache magenta after each drop: worst {:.4} % of the monitor, desktop's own before the test {:.4} % -> {}",
            pct(worst_magenta),
            pct(t.baseline_magenta),
            if cache_ok { "PASS (no bubble pixel in the cache)" } else { "FAIL (bubble pixels in the cache)" }
        );
        let mut gap_ok = true;
        if gaps.is_empty() {
            println!("visible gap: no frame watcher data");
        } else {
            let with_gap: Vec<&Gap> = gaps.iter().filter(|g| g.missing > 0).collect();
            let worst = gaps.iter().map(|g| g.ms).fold(0.0, f64::max);
            let missing: usize = gaps.iter().map(|g| g.missing).sum();
            let avg = if with_gap.is_empty() {
                0.0
            } else {
                with_gap.iter().map(|g| g.ms).sum::<f64>() / with_gap.len() as f64
            };
            println!(
                "visible gap (frame watcher, {} hold runs): {} run(s) with the bubble missing from the screen, {missing} frame(s) in total; gap avg {:.1} / max {:.1} ms",
                gaps.len(),
                with_gap.len(),
                avg,
                worst
            );
            if gaps.iter().any(|g| !g.returned) {
                gap_ok = false;
            }
            if t.style == DropStyle::Around && !with_gap.is_empty() {
                gap_ok = false;
            }
        }
        let mut ok = affinity_ok && blur_ok && cache_ok && stale == 0 && no_frame == 0 && gap_ok;
        if t.style == DropStyle::Around {
            // The other styles cloak on purpose (that is what is being measured).
            ok &= hides == 0 && shown_ok;
        }
        println!(
            "affinity: {}",
            if affinity_ok { "PASS (WDA_NONE on both windows)" } else { "FAIL" }
        );
        println!("drop test: {}", if ok { "PASS" } else { "FAIL" });
        if !ok {
            fail_snapshot();
        }
        let errors = self.gfx.gpu.error_count();
        println!("wgpu validation errors: {errors}");
        if errors > 0 {
            fail_snapshot();
        }
    }
}

fn yes_no(b: bool) -> &'static str {
    if b {
        "yes"
    } else {
        "NO"
    }
}

struct DiffStats {
    changed: usize,
    total: usize,
    changed_fraction: f64,
    max: u8,
}

/// BGRA diff over a rect of a `width`-wide image: pixels where any channel moved by more than 8.
fn diff_stats(a: &[u8], b: &[u8], width: u32, rect: (u32, u32, u32, u32)) -> DiffStats {
    let (rx, ry, rw, rh) = rect;
    let (mut changed, mut max) = (0usize, 0u8);
    for y in ry..ry + rh {
        for x in rx..rx + rw {
            let i = ((y * width + x) * 4) as usize;
            let d = (0..3)
                .map(|c| a[i + c].abs_diff(b[i + c]))
                .max()
                .unwrap_or(0);
            max = max.max(d);
            if d > 8 {
                changed += 1;
            }
        }
    }
    let total = (rw * rh) as usize;
    DiffStats {
        changed,
        total,
        changed_fraction: changed as f64 / total.max(1) as f64,
        max,
    }
}

/// Fraction of the pixels of a rect (BGRA) that are pure magenta, the colour of the probe.
fn magenta_fraction(bgra: &[u8], width: u32, rect: (u32, u32, u32, u32)) -> f64 {
    let (rx, ry, rw, rh) = rect;
    let mut n = 0usize;
    for y in ry..ry + rh {
        for x in rx..rx + rw {
            let i = ((y * width + x) * 4) as usize;
            if bgra.len() >= i + 4 && bgra[i + 2] > 240 && bgra[i + 1] < 16 && bgra[i] > 240 {
                n += 1;
            }
        }
    }
    n as f64 / (rw * rh).max(1) as f64
}

/// (transparent, partial, opaque) pixel counts of a premultiplied layer.
fn layer_coverage(layer: &[u8]) -> (usize, usize, usize) {
    let (mut t, mut p, mut o) = (0, 0, 0);
    for px in layer.as_chunks::<4>().0 {
        match px[3] {
            0 => t += 1,
            255 => o += 1,
            _ => p += 1,
        }
    }
    (t, p, o)
}

/// Premultiplied RGBA to straight alpha, for viewing a layer as a PNG.
fn unpremultiply(layer: &[u8]) -> Vec<u8> {
    let mut out = layer.to_vec();
    for px in out.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        if a > 0 && a < 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    out
}

fn save_png(path: &Path, rgba: &[u8], w: u32, h: u32) -> Result<(), String> {
    image::save_buffer(path, rgba, w, h, image::ExtendedColorType::Rgba8)
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn abs(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn surface_state(s: &wgpu::CurrentSurfaceTexture) -> &'static str {
    match s {
        wgpu::CurrentSurfaceTexture::Success(_) => "success",
        wgpu::CurrentSurfaceTexture::Suboptimal(_) => "suboptimal",
        wgpu::CurrentSurfaceTexture::Timeout => "timeout",
        wgpu::CurrentSurfaceTexture::Occluded => "occluded",
        wgpu::CurrentSurfaceTexture::Outdated => "outdated",
        wgpu::CurrentSurfaceTexture::Lost => "lost",
        wgpu::CurrentSurfaceTexture::Validation => "validation error",
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// `YYYYMMDD-HHMMSS-mmm` in UTC, without a date crate.
fn utc_stamp() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs() as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}-{:03}",
        rem / 3_600,
        rem % 3_600 / 60,
        rem % 60,
        now.subsec_millis()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamp_is_well_formed() {
        let s = utc_stamp();
        assert_eq!(s.len(), 19, "{s}");
        assert!(s.starts_with("20"), "{s}");
    }

    #[test]
    fn unpremultiply_restores_colour() {
        let out = unpremultiply(&[50, 100, 150, 200, 9, 9, 9, 0, 1, 2, 3, 255]);
        assert_eq!(&out[..4], &[64, 128, 191, 200]);
        assert_eq!(&out[4..8], &[9, 9, 9, 0]);
        assert_eq!(&out[8..], &[1, 2, 3, 255]);
    }

    fn wf(ms: i64, seen: bool) -> WatchFrame {
        WatchFrame {
            time: ms * 10_000,
            seen,
        }
    }

    #[test]
    fn gap_is_zero_when_the_bubble_is_always_there() {
        let frames = [wf(0, true), wf(8, true), wf(16, true)];
        let g = analyse_gap(&frames, 0, 100 * 10_000);
        assert_eq!((g.missing, g.returned), (0, true));
    }

    #[test]
    fn gap_runs_from_first_missing_frame_to_the_first_return() {
        let frames = [
            wf(0, true),
            wf(10, false),
            wf(17, false),
            wf(30, true),
            wf(40, true),
        ];
        let g = analyse_gap(&frames, 0, 100 * 10_000);
        assert_eq!((g.missing, g.returned), (2, true));
        assert!((g.ms - 20.0).abs() < 1e-9);
        // Frames outside the window are ignored.
        let g = analyse_gap(&frames, 25 * 10_000, 100 * 10_000);
        assert_eq!(g.missing, 0);
    }

    #[test]
    fn gap_reports_a_bubble_that_never_came_back() {
        let frames = [wf(0, true), wf(10, false), wf(20, false)];
        let g = analyse_gap(&frames, 0, 50 * 10_000);
        assert!(!g.returned);
        assert_eq!(g.missing, 2);
    }

    #[test]
    fn rect_history_unites_a_bucket_and_keeps_the_newest_rect() {
        let mut h = RectHistory::default();
        // Three rects in the same instant (one bucket) become one box covering all three.
        h.record((0, 0, 10, 10));
        h.record((5, 5, 20, 20));
        h.record((30, 0, 40, 10));
        assert_eq!(h.recent(), vec![(0, 0, 40, 20)]);
        // An old rect drops out of the window, the newest stays whatever its age.
        let old = Instant::now() - Duration::from_secs(1);
        h.entries.clear();
        h.entries.push_back((old, (1, 1, 2, 2)));
        h.entries.push_back((old, (3, 3, 4, 4)));
        assert_eq!(h.recent(), vec![(3, 3, 4, 4)]);
    }

    #[test]
    fn diff_counts_only_big_changes() {
        let a = vec![10u8; 4 * 4 * 4];
        let mut b = a.clone();
        b[0] = 40; // one pixel off by 30
        b[4] = 14; // one pixel off by 4, below the threshold
        let d = diff_stats(&a, &b, 4, (0, 0, 4, 4));
        assert_eq!((d.changed, d.total, d.max), (1, 16, 30));
    }
}
