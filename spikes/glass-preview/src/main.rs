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

// `log` first: its macros (`outln!`, `errln!`) are used by every module below.
#[macro_use]
mod log;
mod capture;
mod click_check;
mod demo;
mod gfx;
mod hit_test;
mod input_window;
mod panel;
mod scheme;
mod settings;
mod shape;
mod win;

use std::{
    collections::VecDeque,
    fmt::Display,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use capture::{Capture, FrameWatcher, Region, Snapshotter, WatchFrame};
use gfx::{stage_px, window_size, Gfx, PresentInfo, Scene, SurfaceWin};
use input_window::InputWindow;
use panel::{Action, BlurStats, PanelStats, RefreshStats, SchemeStats};
use scheme::SchemeState;
use settings::{Card, Settings};
use shape::Shape;
use win::HideMethod;
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition, PhysicalSize},
    event::{ElementState, InnerSizeWriter, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::{Key, NamedKey},
    platform::windows::WindowAttributesExtWindows,
    window::{Window, WindowId, WindowLevel},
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
    /// Self-test: the probe thread of `click_check` finished.
    ClickCheckDone(click_check::Report),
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
                outln!("{USAGE}");
                std::process::exit(0);
            }
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(args)
}

/// Ends the event loop and records why, so that a silent exit still leaves a trace
/// (`log::exit_reason`: stderr and `out/exit.log`). Every way out of the loop goes through here.
fn quit(el: &ActiveEventLoop, reason: impl Display) {
    log::exit_reason(&reason.to_string());
    el.exit();
}

fn main() -> ExitCode {
    log::install_panic_hook();
    win::make_dpi_aware();
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            errln!("error: {e}");
            log::exit_reason(&format!("bad command line: {e}"));
            return ExitCode::FAILURE;
        }
    };
    let event_loop = match EventLoop::<UserEvent>::with_user_event().build() {
        Ok(l) => l,
        Err(e) => {
            errln!("error: event loop: {e}");
            log::exit_reason(&format!("the event loop could not start: {e}"));
            return ExitCode::FAILURE;
        }
    };
    let proxy = event_loop.create_proxy();
    let mut app = App::new(args, proxy);
    if let Err(e) = event_loop.run_app(&mut app) {
        errln!("error: {e}");
        log::exit_reason(&format!("the event loop failed: {e}"));
        return ExitCode::FAILURE;
    }
    // `app` drops here, which stops any capture session.
    let failure = app.failure.take();
    drop(app);
    match failure {
        Some(msg) => {
            errln!("error: {msg}");
            ExitCode::FAILURE
        }
        None if SNAPSHOT_FAILED.load(Ordering::SeqCst) => {
            log::exit_reason("a self-test check failed (exit code 1)");
            ExitCode::FAILURE
        }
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
    /// Size of the bubble window (glass plus stage): changes with the glass size and with
    /// the blur reach.
    window_size: [u32; 2],
    /// The silhouette the scheme luma was measured under.
    shape: Shape,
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
    /// Invisible, glass-shaped: takes the drag, wheel and keys; the bubble itself is
    /// click-through (see `hit_test.rs`).
    input: InputWindow,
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
    /// A scheme cross-fade is running but the last frame was not drawn (resize in flight, no
    /// backdrop, swap chain not ready): try again then, so the fade still ends.
    fade_due: Option<Instant>,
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
    /// Light/dark scheme of the veil: the measured backdrop luma, the auto decision and the
    /// cross-fade. Its value is mirrored into `settings.glass.scheme`.
    scheme: SchemeState,
    /// Rects of the bubble's window over the last moments, for the drop refresh.
    rects: RectHistory,
    /// Per-frame log of the bubble; only kept while a self-test (or trace) wants it.
    frame_log: Option<Vec<FrameRec>>,
    no_exclude: bool,
    /// Self-test: what the real drag and wheel did to the bubble during the click check.
    click_audit: Option<ClickAudit>,
}

/// What the app did with the synthetic drag and wheel of the click check, noted by the input
/// handlers and judged when the probe thread is done. Positions are glass centres (the wheel
/// resizes around the centre, so the centre is what a drag moves).
#[derive(Default)]
struct ClickAudit {
    label: String,
    drag_delta: (i32, i32),
    centre_before: (i32, i32),
    glass_before: [f32; 2],
    radius_before: f32,
    /// Glass size right after the wheel notch was handled.
    glass_after_wheel: Option<[f32; 2]>,
    /// Glass centre when the left button was released after the drag.
    centre_at_release: Option<(i32, i32)>,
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
            errln!("trace/s: {}", line.join(" "));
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
        quit(el, format_args!("error: {msg}"));
        self.failure = Some(msg);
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
            UserEvent::ClickCheckDone(report) => run.on_click_check_done(el, report),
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
            } else if id == run.input.id() {
                "input"
            } else {
                "panel"
            };
            let name = format!("{event:?}");
            let kind = name.split(['(', ' ', '{']).next().unwrap_or("?");
            t.count(format!("{who}:{kind}"));
        }
        let result = if id == run.bubble.window.id() {
            run.bubble_event(el, &self.proxy, event)
        } else if id == run.input.id() {
            run.input_event(el, &self.proxy, event)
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

        // Bubble window: borderless, transparent (no redirection bitmap: the content is a
        // DirectComposition swap chain with premultiplied alpha), always on top. Created
        // hidden: the first backdrop is grabbed before it is ever on screen. No display
        // affinity is set here or anywhere else, unless live mode is switched on.
        let window = window_size(&settings);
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
        // through the invisible input window shaped like it (`hit_test.rs`).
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

        outln!(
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
                outln!("hotkey {} unavailable: {e}", win::HOTKEY_NAME);
                format!("{} unavailable", win::HOTKEY_NAME)
            }
        };

        let mut run = Self {
            proxy: proxy.clone(),
            applied: Applied {
                window_size: window,
                shape: Shape::from_params(&settings.glass),
                card: settings.card,
                paused: settings.pause_capture,
            },
            scheme: SchemeState::new(settings.glass.scheme),
            gfx,
            bubble: Bubble {
                window: bubble_window,
                surf,
                scene,
                drag: None,
            },
            input,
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
            no_exclude: args.no_exclude,
            click_audit: None,
        };
        outln!("{}", run.affinity_line("startup"));
        outln!(
            "dpi: per-monitor v2 {} (rects are device pixels); drop-refresh margin {} px, history {} ms",
            if win::per_monitor_v2() { "yes" } else { "NO" },
            run.exclude_margin(),
            EXCLUDE_HISTORY.as_millis()
        );
        outln!("{}", run.stage_line());
        // Pinned scheme modes need no measurement: take the value now.
        run.scheme_retarget();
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

    /// One log line about the transparent frame around the glass.
    fn stage_line(&self) -> String {
        let r = self.settings.effective_glass().resolve();
        let [w, h] = window_size(&self.settings);
        format!(
            "stage: {} px frame (draw margin {} + blur reach {}, minimum {}), window {w}x{h}",
            stage_px(&self.settings),
            r.margin,
            r.blur_reach_px(),
            gfx::MIN_STAGE_PX
        )
    }

    /// Keeps the surface and the scene at the window's real size. True when the scene was
    /// rebuilt (its backdrop texture was filled again by `restore_backdrop`).
    fn sync_bubble_size(&mut self) -> bool {
        let [w, h] = self.window_size();
        self.bubble.surf.resize(&self.gfx.gpu.device, w, h);
        if self.bubble.scene.size != [w, h] && w > 0 && h > 0 {
            self.bubble.scene = Scene::new(&self.gfx, [w, h], &self.settings);
            self.last_read = None;
            self.restore_backdrop();
            return true;
        }
        false
    }

    /// Moves the bubble window, and the input window with it, to `pos`; with `size` it also
    /// resizes them, position and size in one `SetWindowPos` each (so the window never has
    /// the new position with the old size). The input window is reshaped to the glass.
    fn place_bubble(&mut self, pos: (i32, i32), size: Option<[u32; 2]>) {
        let outer = size.map(|s| (s[0], s[1]));
        if let Err(e) = win::set_window_rect(&self.bubble.window, pos.0, pos.1, outer) {
            errln!("place bubble: {e}");
        }
        self.follow_input_window();
        if let Some(want) = size {
            let got = self.window_size();
            if got != want {
                errln!(
                    "bubble resize mismatch: asked for {}x{}, the window is {}x{}",
                    want[0],
                    want[1],
                    got[0],
                    got[1]
                );
            }
        }
    }

    /// Puts the input window over the bubble window (same rect) and shapes it like the glass.
    /// Cheap when nothing changed, so it is also called after the system moved or resized the
    /// bubble (a DPI change).
    fn follow_input_window(&mut self) {
        let Some(rect) = win::raw_window_rect(&self.bubble.window) else {
            return;
        };
        if let Err(e) = self.input.follow(rect) {
            errln!("move input window: {e}");
        }
        let size = [
            (rect.2 - rect.0).max(0) as u32,
            (rect.3 - rect.1).max(0) as u32,
        ];
        if let Err(e) = self
            .input
            .shape_to(Shape::from_params(&self.settings.glass), size)
        {
            errln!("shape input window: {e}");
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
        fail_snapshot();
        quit(el, format_args!("self-test failure: {msg}"));
    }

    /// Startup, default mode: grab the monitor while the bubble has never been on screen,
    /// then show it.
    fn initial_snapshot(&mut self) -> Result<(), String> {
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

    fn show_first_time(&mut self) {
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
        // A rebuilt scene was filled by `restore_backdrop` already: upload only once.
        let rebuilt = self.sync_bubble_size();
        // A flat test card (dark, light) is its own backdrop; everything else (the real look,
        // the probe) refracts the captured one.
        if !rebuilt && self.bubble.scene.size == size && self.settings.card.level().is_none() {
            if let Some(b) = &self.backdrop {
                self.bubble.scene.upload(&self.gfx, &b.bgra);
                self.bubble.scene.gen = self.backdrop_gen;
            }
        }
        self.scheme_measure();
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

    // -------------------------------------------------------------------------------
    // Scheme (light / dark veil)
    // -------------------------------------------------------------------------------

    /// Measures the backdrop under the glass and lets the scheme follow. Called when the
    /// backdrop, the test card or the glass shape changed, never per frame. A flat test card
    /// is its own backdrop; the probe is not a backdrop at all.
    fn scheme_measure(&mut self) {
        let card = self.settings.card;
        if card == Card::Probe {
            return;
        }
        let luma = match card.level() {
            Some(level) => Some(level),
            None => self.backdrop.as_ref().and_then(|b| {
                scheme::mean_luma(&b.bgra, b.size, Shape::from_params(&self.settings.glass))
            }),
        };
        if let Some(luma) = luma {
            self.scheme.measure(luma);
        }
        self.scheme_retarget();
    }

    /// Points the scheme at what the mode asks for (a flip starts a cross-fade) and mirrors
    /// the value into the glass parameters. No GPU write: returns `(fade started, value
    /// changed)` and the caller writes the uniforms once.
    fn scheme_follow_mode(&mut self) -> (bool, bool) {
        let started = self
            .scheme
            .retarget(self.settings.scheme_mode, Instant::now());
        (started, self.mirror_scheme_value())
    }

    /// Copies the scheme being drawn into the glass parameters; true when it differed.
    fn mirror_scheme_value(&mut self) -> bool {
        let value = self.scheme.value();
        if (self.settings.glass.scheme - value).abs() > 1e-6 {
            self.settings.glass.scheme = value;
            return true;
        }
        false
    }

    /// `scheme_follow_mode` plus the uniform write and the redraw it calls for.
    fn scheme_retarget(&mut self) {
        let (started, changed) = self.scheme_follow_mode();
        if changed {
            self.bubble.scene.sync(&self.gfx, &self.settings);
            self.panel_stats_changed();
        }
        if started {
            self.bubble.window.request_redraw();
        }
    }

    /// Advances a running cross-fade to now and writes the new value (one uniform write).
    /// Called at the start of every bubble frame attempt, drawn or not.
    fn advance_scheme_fade(&mut self) {
        if !self.scheme.animating() {
            return;
        }
        self.scheme.advance(Instant::now());
        if self.mirror_scheme_value() {
            self.bubble.scene.sync(&self.gfx, &self.settings);
            self.panel_stats_changed();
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
                    outln!(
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
                outln!(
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
            outln!("{}", self.affinity_line("live backdrop on"));
            self.start_live(proxy)?;
            self.status = "live backdrop on: the bubble has WDA_EXCLUDEFROMCAPTURE".into();
        } else {
            self.live = None; // stops the session
            if let Err(e) = win::set_capture_exclusion(&self.bubble.window, false) {
                self.status = format!("could not remove the display affinity: {e}");
            }
            outln!("{}", self.affinity_line("live backdrop off"));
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
        outln!(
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
        // The window is the glass plus the stage; the stage follows the resolved blur, so
        // the window changes size with Appearance as well as with the glass size.
        let size = window_size(&self.settings);
        let resized = size != self.applied.window_size;
        if resized {
            self.resize_bubble(size);
            self.applied.window_size = size;
            outln!("{}", self.stage_line());
        }
        let shape = Shape::from_params(&self.settings.glass);
        // The input window takes the new glass shape (also without a resize).
        self.follow_input_window();
        self.sync_bubble_size();
        // The scheme the glass is drawn with: a mode change takes effect here (a cross-fade
        // starts), then the uniforms are written once.
        self.scheme_follow_mode();
        self.bubble.scene.sync(&self.gfx, &self.settings);
        let card_changed = self.settings.card != self.applied.card;
        if card_changed {
            self.applied.card = self.settings.card;
            self.restore_backdrop();
        }
        if card_changed || shape != self.applied.shape {
            self.applied.shape = shape;
            // The luma is taken under the glass shape from the card or the capture. A capture
            // of the old window size is not measured: the new one is read below
            // (`follow_bubble`) and measured when it is installed.
            let backdrop_fits = self
                .backdrop
                .as_ref()
                .is_some_and(|b| b.size == self.window_size());
            if self.settings.card.level().is_some() || backdrop_fits {
                self.scheme_measure();
            }
        }
        if self.settings.pause_capture != self.applied.paused {
            self.applied.paused = self.settings.pause_capture;
            if let Some(c) = &self.live {
                c.set_paused(self.settings.pause_capture);
            }
        }
        self.follow_bubble(proxy)?;
        if resized {
            // Draw the new size now, so the resized window never shows an old or empty frame.
            self.render_bubble();
        } else {
            self.bubble.window.request_redraw();
        }
        self.panel.window.request_redraw();
        Ok(())
    }

    /// Resizes the window around its centre (which is the glass centre) to `window` pixels:
    /// new position and new size in one call.
    fn resize_bubble(&mut self, window: [u32; 2]) {
        let origin = resized_origin(self.window_pos(), self.window_size(), window);
        self.place_bubble(origin, Some(window));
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
    fn save_frame(&mut self) -> Result<PathBuf, String> {
        let backdrop = self
            .backdrop
            .as_ref()
            .filter(|b| b.size == self.bubble.scene.size)
            .ok_or("no backdrop captured yet")?;
        let [w, h] = self.bubble.scene.size;
        let layer = gfx::render_offscreen(&self.gfx, &mut self.bubble.scene, &self.settings)?;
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
        // The bubble takes no mouse or keyboard input (it is click-through); the glass's input
        // arrives at the input window, see `input_event`.
        match event {
            WindowEvent::CloseRequested => quit(el, "the bubble window was closed"),
            WindowEvent::Resized(_) => {
                self.sync_bubble_size();
                self.follow_input_window();
                self.follow_bubble(proxy)?;
                self.bubble.window.request_redraw();
            }
            WindowEvent::Moved(_) => {
                self.follow_input_window();
                self.follow_bubble(proxy)?;
                self.panel_stats_changed();
            }
            WindowEvent::ScaleFactorChanged {
                mut inner_size_writer,
                ..
            } => self.keep_window_size(&mut inner_size_writer),
            WindowEvent::RedrawRequested => {
                self.render_bubble();
            }
            _ => {}
        }
        Ok(())
    }

    /// The window's size is in device pixels whatever the monitor's scale: when the system
    /// wants to rescale it for another monitor (`WM_DPICHANGED`), the answer is the size the
    /// settings ask for.
    fn keep_window_size(&self, writer: &mut InnerSizeWriter) {
        let want = window_size(&self.settings);
        if let Err(e) = writer.request_inner_size(PhysicalSize::new(want[0], want[1])) {
            errln!("scale factor change: cannot keep the window size: {e}");
        }
    }

    /// Input window: the drag, the wheel and the keys. Only the glass shape can be hit, so
    /// everything here happens on the glass.
    fn input_event(
        &mut self,
        el: &ActiveEventLoop,
        proxy: &EventLoopProxy<UserEvent>,
        event: WindowEvent,
    ) -> Result<(), String> {
        match event {
            WindowEvent::CloseRequested => quit(el, "the input window was closed"),
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && event.logical_key == Key::Named(NamedKey::Escape) =>
            {
                if let Some(snap) = &mut self.snapshot {
                    if matches!(snap.phase, SnapPhase::Escape { .. }) {
                        snap.phase = SnapPhase::Done;
                        outln!("escape check: PASS (Escape pressed over the glass reached the input window and quit the app)");
                    }
                }
                quit(el, "Esc key")
            }
            WindowEvent::ScaleFactorChanged {
                mut inner_size_writer,
                ..
            } => self.keep_window_size(&mut inner_size_writer),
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
                    click_check::GLASS_PRESSES.fetch_add(1, Ordering::SeqCst);
                }
                ElementState::Released => {
                    if let Some(drag) = self.bubble.drag.take() {
                        let at = self.glass_centre();
                        if let Some(audit) = self.click_audit.as_mut() {
                            audit.centre_at_release = Some(at);
                        }
                        self.end_drag(drag.moved);
                    }
                    click_check::GLASS_RELEASES.fetch_add(1, Ordering::SeqCst);
                }
            },
            WindowEvent::CursorMoved { .. } => {
                let mut move_to = None;
                if let (Some(drag), Some((cx, cy))) = (&mut self.bubble.drag, win::cursor_pos()) {
                    let target = (cx - drag.grab.0, cy - drag.grab.1);
                    let now = self.bubble.window.outer_position().ok().map(|p| (p.x, p.y));
                    if now != Some(target) {
                        drag.moved = true;
                        move_to = Some(target);
                    }
                }
                if let Some(target) = move_to {
                    self.place_bubble(target, None);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let notches = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => (p.y / 120.0) as f32,
                };
                self.wheel_resize(notches, proxy)?;
                let size = self.settings.glass.size_px;
                if let Some(audit) = self.click_audit.as_mut() {
                    audit.glass_after_wheel.get_or_insert(size);
                }
                click_check::GLASS_WHEELS.fetch_add(1, Ordering::SeqCst);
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
    ///
    /// A running scheme cross-fade advances here whether or not the frame could be drawn, and
    /// whatever the outcome it is owed a follow-up (`fade_follow_up`), so it always ends.
    fn render_bubble(&mut self) -> bool {
        self.sync_bubble_size();
        self.advance_scheme_fade();
        let drawn = self.draw_bubble();
        match fade_follow_up(self.scheme.animating(), drawn) {
            FadeFollowUp::Nothing => self.fade_due = None,
            FadeFollowUp::RedrawNow => {
                self.fade_due = None;
                self.bubble.window.request_redraw();
            }
            FadeFollowUp::RedrawSoon => {
                self.fade_due = Some(Instant::now() + FADE_RETRY);
            }
        }
        drawn
    }

    fn draw_bubble(&mut self) -> bool {
        let scene = &self.bubble.scene;
        if !self.shown
            || !scene.fits(&self.settings)
            || !(scene.has_backdrop() || self.settings.card != Card::Off)
        {
            // Not shown yet, resize in flight, or nothing captured yet: the next event redraws.
            if self.frame_log.is_some() {
                errln!(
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
        // The layers demo brings its GPU state up to date here (a no-op for the plain look).
        // The plan decides which passes the frame has, so this comes before the pass names.
        if let Err(e) = self.bubble.scene.prepare(&self.gfx, &self.settings) {
            errln!("bubble render skipped: {e}");
            return false;
        }
        let scene = &self.bubble.scene;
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
                    errln!("bubble frame skipped: {}", surface_state(&other));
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
        let names = scene.pass_names(&self.settings);
        let ts = timer.begin(names.len());
        let (frame_gen, blur) = (
            scene.gen,
            names.iter().any(|n| n.starts_with("blur H")),
        );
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
            timer.after_submit(&names);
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
            WindowEvent::CloseRequested => quit(el, "the control panel was closed"),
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
        let resolved = self.settings.effective_glass().resolve();
        self.stats = PanelStats {
            blur: BlurStats {
                sigma_px: resolved.sigma_px,
                decimation: resolved.decimation,
                reach_px: resolved.blur_reach_px(),
                margin: resolved.margin,
                stage_px: stage_px(&self.settings),
            },
            scheme: SchemeStats {
                luma: self.scheme.luma(),
                auto_light: self.scheme.auto_light(),
                value: self.scheme.value(),
                fading: self.scheme.animating(),
            },
            fps: if active { t.ema_fps } else { 0.0 },
            interval_ms: t.interval,
            cpu_ms: t.cpu_ms,
            renders: t.renders,
            gpu: self.gfx.timer.latest(),
            demo: self.bubble.scene.demo_facts(&self.settings),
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
        // The last bubble frame's timestamp readback finishes only when the device is polled;
        // an idle bubble never polls again, so the panel does it (non-blocking) before it
        // reads the numbers. The panel redraws once more 350 ms after the last bubble frame.
        if self.gfx.timer.is_pending() {
            let _ = self.gfx.gpu.device.poll(wgpu::PollType::Poll);
        }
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
                    errln!("error: {e}");
                    self.failure_exit(el, e);
                }
            } else {
                soonest(t);
            }
        }
        for slot in [&mut self.bubble_retry, &mut self.fade_due] {
            if let Some(t) = *slot {
                if t <= now {
                    *slot = None;
                    self.bubble.window.request_redraw();
                } else {
                    soonest(t);
                }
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
    /// Which look the click check is running at (default flow).
    click_stage: ClickStage,
    /// The Appearance value to put back after the tinted click check.
    old_appearance: f32,
}

#[derive(PartialEq, Eq)]
enum SnapPhase {
    /// Shown, waiting for two rendered frames and the DWM to settle.
    Rendering {
        settle_until: Option<Instant>,
    },
    /// Live flow: capture restarted, waiting for its first frame.
    Final,
    /// Default flow: the click check (probe thread with real input) is running.
    Clicks,
    /// Default flow, last step: Escape is pressed over the glass; the app must quit by it.
    Escape {
        deadline: Instant,
    },
    Done,
}

/// The two looks the click check runs at: the default stage frame and the widest one (the
/// frame that was the problem: up to 139 px of transparent window).
#[derive(Clone, Copy, PartialEq, Eq)]
enum ClickStage {
    Default,
    Tinted,
}

const SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(60);
/// How long Escape may take to end the app in the self-test.
const ESCAPE_TIMEOUT: Duration = Duration::from_secs(3);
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
            click_stage: ClickStage::Default,
            old_appearance: 0.5,
        }
    }
}

fn fail_snapshot() {
    SNAPSHOT_FAILED.store(true, Ordering::SeqCst);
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
            quit(el, "self-test finished (live flow)");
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
            errln!("snapshot failed: timed out (no backdrop or no rendered frames)");
            fail_snapshot();
            quit(el, "self-test timed out");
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
                        errln!("snapshot failed: {e}");
                        fail_snapshot();
                        quit(el, format_args!("self-test failed: {e}"));
                    }
                } else {
                    // Default flow: first the click check at the default look (the app
                    // continues in `on_click_check_done`), then the proofs, then Escape.
                    snap.phase = SnapPhase::Clicks;
                    if let Err(e) = self.begin_click_check("default look") {
                        errln!("snapshot failed: {e}");
                        fail_snapshot();
                        quit(el, format_args!("self-test failed: {e}"));
                    }
                }
                Some(deadline)
            }
            SnapPhase::Rendering {
                settle_until: Some(t),
            } => Some(t.min(deadline)),
            SnapPhase::Escape { deadline: esc } => {
                if now >= esc {
                    outln!("escape check: FAIL (Escape pressed over the glass did not quit the app within {} s)", ESCAPE_TIMEOUT.as_secs());
                    fail_snapshot();
                    snap.phase = SnapPhase::Done;
                    quit(el, "self-test: Escape did not quit the app");
                    None
                } else {
                    Some(esc.min(deadline))
                }
            }
            SnapPhase::Done => None,
            _ => Some(deadline),
        }
    }

    /// The window rect inside the backdrop that holds the glass itself.
    fn glass_rect(&self) -> (u32, u32, u32, u32) {
        let g = self.settings.glass_size();
        let stage = stage_px(&self.settings);
        (stage, stage, g[0], g[1])
    }

    /// The probe points for the bubble as it is now.
    fn click_plan(&self) -> Result<click_check::Plan, String> {
        let rect = win::raw_window_rect(&self.bubble.window).ok_or("no bubble window rect")?;
        let stage = stage_px(&self.settings) as i32;
        Ok(click_check::Plan::new(
            rect,
            stage,
            &Shape::from_params(&self.settings.glass),
        ))
    }

    /// Self-test: the system's own hit test (`WindowFromPoint`, no input is sent) must give the
    /// input window on the glass and must give neither it nor the bubble on the transparent
    /// frame, including the cut-off corners of the glass's bounding box. Prints one line;
    /// `true` when it holds. The click check proves the same with real clicks.
    fn check_hit_points(&self, label: &str) -> bool {
        let plan = match self.click_plan() {
            Ok(p) => p,
            Err(e) => {
                outln!("hit points ({label}): FAIL ({e})");
                return false;
            }
        };
        let input = win::hwnd_value(self.input.window());
        let bubble = win::hwnd_value(&self.bubble.window);
        let glass_ok = win::window_from_point(plan.glass_point.0, plan.glass_point.1) == input;
        let frame_hits = plan
            .stage_points
            .iter()
            .filter(|(x, y)| {
                let hit = win::window_from_point(*x, *y);
                hit == input || hit == bubble
            })
            .count();
        let ok = glass_ok && frame_hits == 0;
        outln!(
            "hit points ({label}): the glass point gives the input window: {}; {frame_hits}/{} frame points give the input window or the bubble -> {}",
            yes_no(glass_ok),
            plan.stage_points.len(),
            if ok {
                "PASS (only the glass shape can be hit)"
            } else {
                "FAIL"
            }
        );
        ok
    }

    /// Self-test: starts the probe thread of `click_check` at the current look: real clicks at
    /// the transparent frame must reach a window of another thread under the bubble, real
    /// input on the glass must reach the input window. The mouse moves for about a second.
    fn begin_click_check(&mut self, label: &str) -> Result<(), String> {
        let plan = self.click_plan()?;
        if !self.check_hit_points(label) {
            fail_snapshot();
        }
        self.click_audit = Some(ClickAudit {
            label: label.to_string(),
            drag_delta: plan.drag_delta,
            centre_before: self.glass_centre(),
            glass_before: self.settings.glass.size_px,
            radius_before: self.settings.glass.corner_radius_px,
            ..Default::default()
        });
        outln!(
            "click check ({label}): stage {} px, window {:?}; {} frame points and the glass centre get real clicks (the mouse moves for a moment)",
            stage_px(&self.settings),
            plan.window,
            plan.stage_points.len()
        );
        let proxy = self.proxy.clone();
        click_check::spawn(plan, move |report| {
            let _ = proxy.send_event(UserEvent::ClickCheckDone(report));
        });
        Ok(())
    }

    /// Self-test: the probe thread is done. Judge what the app did with the drag and the wheel,
    /// put the bubble back, and go on: the tinted look next, then the proofs and Escape.
    fn on_click_check_done(
        &mut self,
        el: &ActiveEventLoop,
        report: click_check::Report,
    ) -> Result<(), String> {
        let (Some(audit), Some(stage)) = (
            self.click_audit.take(),
            self.snapshot.as_ref().map(|s| s.click_stage),
        ) else {
            return Ok(());
        };
        for p in &report.probes {
            outln!("  {} -> {}", p.what, if p.ok { "PASS" } else { "FAIL" });
        }
        let want = (
            audit.centre_before.0 + audit.drag_delta.0,
            audit.centre_before.1 + audit.drag_delta.1,
        );
        let drag_ok = audit.centre_at_release == Some(want);
        outln!(
            "  the drag moved the glass: centre {:?} -> {:?}, wanted {:?} -> {}",
            audit.centre_before,
            audit.centre_at_release,
            want,
            if drag_ok { "PASS" } else { "FAIL" }
        );
        let wheel_ok = audit
            .glass_after_wheel
            .is_some_and(|s| s[0] > audit.glass_before[0] && s[1] > audit.glass_before[1]);
        outln!(
            "  the wheel notch grew the glass: {:?} -> {:?} -> {}",
            audit.glass_before,
            audit.glass_after_wheel,
            if wheel_ok { "PASS" } else { "FAIL" }
        );
        let ok = report.ok() && drag_ok && wheel_ok;
        outln!(
            "click check ({}): {}",
            audit.label,
            if ok {
                "PASS (the frame lets clicks through to another program's window; the glass takes the click, the wheel and the drag)"
            } else {
                "FAIL"
            }
        );
        if !ok {
            fail_snapshot();
        }

        // Put the glass back: size and radius first (the window resizes around its centre),
        // then the centre.
        let proxy = self.proxy.clone();
        self.settings.glass.size_px = audit.glass_before;
        self.settings.glass.corner_radius_px = audit.radius_before;
        self.apply_settings(&proxy)?;
        let [w, h] = self.window_size();
        self.place_bubble(
            (
                audit.centre_before.0 - (w / 2) as i32,
                audit.centre_before.1 - (h / 2) as i32,
            ),
            None,
        );

        match stage {
            ClickStage::Default => {
                // The widest stage frame: appearance 1 (139 px of transparent window).
                if let Some(snap) = self.snapshot.as_mut() {
                    snap.click_stage = ClickStage::Tinted;
                    snap.old_appearance = self.settings.glass.appearance;
                }
                self.settings.glass.appearance = 1.0;
                self.apply_settings(&proxy)?;
                win::dwm_flush();
                win::dwm_flush();
                if let Err(e) = self.begin_click_check("appearance 1") {
                    errln!("snapshot failed: {e}");
                    fail_snapshot();
                    quit(el, format_args!("self-test failed: {e}"));
                }
            }
            ClickStage::Tinted => {
                if let Some(snap) = self.snapshot.as_mut() {
                    self.settings.glass.appearance = snap.old_appearance;
                    snap.phase = SnapPhase::Done;
                }
                self.apply_settings(&proxy)?;
                win::dwm_flush();
                win::dwm_flush();
                if let Err(e) = self.finish_snapshot_frozen() {
                    errln!("snapshot failed: {e}");
                    fail_snapshot();
                }
                self.begin_escape_probe();
            }
        }
        Ok(())
    }

    /// Self-test, last step: click the glass for the focus and press Escape; the app must end by
    /// it (`input_event` reports and quits), or `snapshot_wake` fails the test at the deadline.
    fn begin_escape_probe(&mut self) {
        let Some(rect) = win::raw_window_rect(&self.bubble.window) else {
            fail_snapshot();
            return;
        };
        if let Some(snap) = self.snapshot.as_mut() {
            snap.phase = SnapPhase::Escape {
                deadline: Instant::now() + ESCAPE_TIMEOUT,
            };
        }
        click_check::spawn_escape(((rect.0 + rect.2) / 2, (rect.1 + rect.3) / 2));
    }

    /// Self-test: after the settle, the scheme is what the backdrop (auto) or the mode asks
    /// for, and no fade is left running.
    fn check_scheme(&self) -> bool {
        let value = self.scheme.value();
        let want = self.scheme.wanted(self.settings.scheme_mode);
        let ok = want == Some(value) && !self.scheme.animating();
        outln!(
            "scheme check: mode {}, backdrop luma {}, scheme {value:.2}, fade running {} -> {}",
            self.settings.scheme_mode.name(),
            self.scheme
                .luma()
                .map_or("none".to_string(), |l| format!("{l:.3}")),
            yes_no(self.scheme.animating()),
            if ok { "PASS" } else { "FAIL" }
        );
        ok
    }

    /// Self-test: at appearance 1 the window must grow to glass + margin + blur reach on
    /// every side, the scene and the capture must follow, a frame must render, and the hit
    /// test must still follow the glass. Then back to the old appearance.
    fn check_stage_follows_appearance(&mut self) -> bool {
        let proxy = self.proxy.clone();
        let old = self.settings.glass.appearance;
        let mut ok = true;
        for appearance in [1.0, old] {
            self.settings.glass.appearance = appearance;
            if let Err(e) = self.apply_settings(&proxy) {
                outln!("stage check: FAIL (apply_settings: {e})");
                return false;
            }
            let want = window_size(&self.settings);
            let r = self.settings.effective_glass().resolve();
            let stage = stage_px(&self.settings);
            let covers = stage >= r.margin + r.blur_reach_px();
            let window = self.window_size();
            let scene = self.bubble.scene.size;
            let capture = self.backdrop.as_ref().map(|b| b.size);
            let rendered = self.render_bubble();
            let good = window == want && scene == want && capture == Some(want) && covers && rendered;
            outln!(
                "stage check (appearance {appearance}): sigma {:.1} px, margin {} + reach {} -> stage {stage} px; window {}x{} (want {}x{}), scene {:?}, capture {:?}, frame rendered {} -> {}",
                r.sigma_px,
                r.margin,
                r.blur_reach_px(),
                window[0],
                window[1],
                want[0],
                want[1],
                scene,
                capture,
                yes_no(rendered),
                if good { "PASS" } else { "FAIL" }
            );
            ok &= good;
            ok &= self.check_hit_points(&format!("appearance {appearance}"));
        }
        ok
    }

    /// Self-test of the layers demo (only when `layers_demo` is on): each toggle gives the
    /// plan `docs/glass-layers.md` predicts (passes: button above icons 6, button under icons
    /// 6, icons under the panel 7, no button 3), a drawn frame leaves nothing to do for the
    /// next `prepare` (event-driven), and the settings are put back. The pass counts assume the
    /// blur is on and the panel blurs.
    fn check_demo(&mut self) -> bool {
        if !self.settings.layers_demo {
            outln!("demo check: skipped (layers_demo is off)");
            return true;
        }
        if !self.settings.effective_glass().resolve().blurs() {
            outln!("demo check: skipped (the blur is off, the pass counts differ)");
            return true;
        }
        let proxy = self.proxy.clone();
        let saved = (
            self.settings.demo_glass_button,
            self.settings.demo_button_under_icons,
            self.settings.demo_icons_under_panel,
        );
        // (button, under icons, icons under panel) -> passes, dependent glass.
        let cases = [
            ((true, false, false), (6, 1)),
            ((true, true, false), (6, 1)),
            ((true, false, true), (7, 2)),
            ((false, false, false), (3, 0)),
        ];
        let mut ok = true;
        for ((button, under, icons_under), (passes, dependent)) in cases {
            self.settings.demo_glass_button = button;
            self.settings.demo_button_under_icons = under;
            self.settings.demo_icons_under_panel = icons_under;
            if let Err(e) = self.apply_settings(&proxy) {
                outln!("demo check: FAIL (apply_settings: {e})");
                return false;
            }
            // The first frame builds the plan; the second is timed (a frame is only timed when
            // no readback is in flight, hence the waits).
            let mut rendered = self.render_bubble();
            self.gfx.gpu.wait();
            rendered &= self.render_bubble();
            self.gfx.gpu.wait();
            let times = self.gfx.timer.latest();
            let gpu_us: f64 = times.iter().map(|(_, t)| t).sum();
            let parts: Vec<String> = times
                .iter()
                .map(|(n, t)| format!("{n} {t:.1}"))
                .collect();
            outln!(
                "demo timing: {} = {gpu_us:.1} us GPU, CPU {:.2} ms per frame",
                parts.join(" + "),
                self.timing.cpu_ms
            );
            let facts = self.bubble.scene.demo_facts(&self.settings);
            // A second prepare right after the frame: nothing changed, so nothing to draw.
            let idle = matches!(
                self.bubble.scene.prepare(&self.gfx, &self.settings),
                Ok(false)
            );
            let good = rendered
                && idle
                && facts.is_some_and(|f| f.passes == passes && f.dependent_glass == dependent);
            outln!(
                "demo check (button {}, under icons {}, icons under panel {}): plan {}, want {passes} passes / {dependent} dependent glass; frame rendered {}, next prepare idle {} -> {}",
                yes_no(button),
                yes_no(under),
                yes_no(icons_under),
                facts.map_or("none".to_string(), |f| format!(
                    "{} passes / {} dependent glass, work region {}",
                    f.passes,
                    f.dependent_glass,
                    f.work_region
                        .map_or("none".to_string(), |[w, h]| format!("{w}x{h}"))
                )),
                yes_no(rendered),
                yes_no(idle),
                if good { "PASS" } else { "FAIL" }
            );
            ok &= good;
        }
        (
            self.settings.demo_glass_button,
            self.settings.demo_button_under_icons,
            self.settings.demo_icons_under_panel,
        ) = saved;
        if let Err(e) = self.apply_settings(&proxy) {
            outln!("demo check: FAIL (apply_settings: {e})");
            return false;
        }
        self.render_bubble();
        ok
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
        outln!("{}", self.affinity_line("snapshot test, bubble visible"));
        let none = |w: &Window| win::display_affinity(w).starts_with("WDA_NONE");
        let affinity_ok = none(&self.bubble.window) && none(&self.panel.window);
        outln!(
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

        // 1b. Only the glass shape can be hit (the click check before this proved it with real
        //     clicks; this is the system's hit test at the same points, after the refreshes).
        if !self.check_hit_points("default look") {
            fail_snapshot();
        }
        // 1c. The scheme settled on what the backdrop (or the mode) asks for.
        if !self.check_scheme() {
            fail_snapshot();
        }

        // 2. The startup grab was taken before the bubble was ever shown.
        outln!(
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
        outln!(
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
            outln!(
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
            outln!(
                "refresh check: PASS (default method '{}' gives a bubble-free backdrop)",
                default_method.name()
            );
        } else {
            outln!(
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
        outln!(
            "snapshot region read (the cost of one drag move, window {}x{}): {:.3} ms average over {reads} reads",
            region.w,
            region.h,
            ms(started.elapsed()) / f64::from(reads)
        );

        // 5b. The stage follows the blur: at the tinted end the window grows to hold the blur
        //     reach, the capture grows with it, and the hit test still follows the glass.
        if !self.check_stage_follows_appearance() {
            fail_snapshot();
        }

        // 6. Back to the real look: probe off, one more refresh, render the bubble over it.
        self.show_probe(false);
        self.refresh_backdrop("self-test, final");
        // 6a. The input window lies over the glass during every grab and must draw nothing: the
        //     final grab (bubble cloaked, input window on screen) equals the startup grab (no
        //     window of ours on screen) where the glass is.
        if let Some(fin) = self.backdrop.as_ref().filter(|b| b.size == first.size) {
            let d = diff_stats(&first.bgra, &fin.bgra, w, self.glass_rect());
            let ok = d.changed_fraction < 0.005;
            outln!(
                "input window check: {} of {} px under the glass differ from the startup grab by > 8 levels ({:.4} %) -> {}",
                d.changed,
                d.total,
                d.changed_fraction * 100.0,
                if ok { "PASS (the input window draws nothing)" } else { "FAIL (or the desktop changed under the glass)" }
            );
            if !ok {
                fail_snapshot();
            }
        }
        // 6b. The layers demo (when on; the probe above always takes the plain path): each
        //     toggle gives its predicted plan, and a drawn frame leaves nothing to do.
        if !self.check_demo() {
            fail_snapshot();
        }
        outln!("{}", self.affinity_line("snapshot test, after refreshes"));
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
        outln!("{}", self.affinity_line("snapshot test, live"));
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
        outln!(
            "exclusion check: baseline (bubble hidden) vs live capture (bubble shown): inside glass rect {} of {} px differ by > 8 levels ({:.4} %), max diff {}; whole window {:.4} %",
            inside.changed, inside.total, inside.changed_fraction * 100.0, inside.max, whole.changed_fraction * 100.0
        );
        outln!("exclusion check: {verdict}");
        if exclusion_on && !absent {
            fail_snapshot();
        }
        if let Some(c) = &self.live {
            let s = c.stats();
            outln!(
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
        outln!("{}", self.affinity_line("live backdrop unchecked"));
        let off_ok = win::display_affinity(&self.bubble.window).starts_with("WDA_NONE")
            && self.live.is_none();
        outln!(
            "live toggle off: {}",
            if off_ok {
                "PASS (WDA_NONE right away, live session stopped, snapshot backdrop in use)"
            } else {
                "FAIL"
            }
        );
        self.set_live(true, &proxy)?;
        outln!("{}", self.affinity_line("live backdrop checked again"));
        let on_ok = win::display_affinity(&self.bubble.window)
            .starts_with("WDA_EXCLUDEFROMCAPTURE")
            && self.live.is_some();
        outln!(
            "live toggle on: {}",
            if on_ok || self.no_exclude {
                "PASS (affinity set, live session running)"
            } else {
                "FAIL"
            }
        );
        self.set_live(false, &proxy)?;
        outln!(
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
        let layer = gfx::render_offscreen(&self.gfx, &mut self.bubble.scene, &self.settings)?;
        let composite = gfx::composite_over(&layer, &fin.bgra);
        let (t, p, o) = layer_coverage(&layer);
        outln!(
            "snapshot: window {w}x{h}, glass {}x{}, corner radius {}",
            self.settings.glass_size()[0],
            self.settings.glass_size()[1],
            self.settings.glass.corner_radius_px
        );
        outln!(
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
            outln!("snapshot: wrote {}", abs(&p).display());
        }
        let times = self.gfx.timer.latest();
        if !times.is_empty() {
            let parts: Vec<String> = times
                .iter()
                .map(|(n, t)| format!("{n} {t:.1} us"))
                .collect();
            outln!("gpu: {}", parts.join(", "));
        }
        outln!(
            "render: last frame CPU {:.2} ms (encode, submit, present), {} frames drawn",
            self.timing.cpu_ms, self.timing.renders
        );
        let errors = self.gfx.gpu.error_count();
        outln!("wgpu validation errors: {errors}");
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
            errln!("drop test failed: timed out");
            fail_snapshot();
            quit(el, "drop test timed out");
            return None;
        }
        if now < due {
            return Some(due);
        }
        let mut t = self.drop_test.take()?;
        let next = match self.drop_test_step(&mut t, el) {
            Ok(next) => next,
            Err(e) => {
                errln!("drop test failed: {e}");
                fail_snapshot();
                t.phase = DropPhase::Done;
                quit(el, format_args!("drop test failed: {e}"));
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
                outln!("{}", self.affinity_line("drop test, start"));
                // The startup grab was taken before the bubble was ever on screen.
                let (clean, _) = self.snap.read_all().ok_or("no snapshot to read")?;
                t.baseline_magenta = count_magenta(&clean);
                t.cache_px = clean.len() / 4;
                outln!(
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
                    Err(e) => outln!("drop test: frame watcher unavailable ({e}); no gap numbers"),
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
                self.place_bubble((lerp(t.from.0, t.to.0), lerp(t.from.1, t.to.1)), None);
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
                    quit(el, "drop test finished");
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
            outln!(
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
        outln!(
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
                outln!(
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
        outln!("---- drop test summary: style {:?}, {n} drops ----", t.style);
        outln!("{}", self.affinity_line("drop test, end"));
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
        outln!("hide/cloak calls during the drops: {hides} (a flicker-free drop needs 0)");
        outln!(
            "bubble frames presented around the drops: {frames}; blur passes in every one: {}; never cloaked or hidden: {}",
            yes_no(blur_ok),
            yes_no(shown_ok)
        );
        outln!(
            "frames drawn after the new backdrop was installed that still held an older one: {stale}; drops with no frame drawn after the install: {no_frame}"
        );
        if !first.is_empty() {
            outln!(
                "install -> first presented frame: min {:.1} / avg {:.1} / max {:.1} ms",
                first.iter().copied().fold(f64::MAX, f64::min),
                first.iter().sum::<f64>() / first.len() as f64,
                first.iter().copied().fold(0.0, f64::max)
            );
        }
        let pct = |n: usize| 100.0 * n as f64 / t.cache_px.max(1) as f64;
        outln!(
            "cache magenta after each drop: worst {:.4} % of the monitor, desktop's own before the test {:.4} % -> {}",
            pct(worst_magenta),
            pct(t.baseline_magenta),
            if cache_ok { "PASS (no bubble pixel in the cache)" } else { "FAIL (bubble pixels in the cache)" }
        );
        let mut gap_ok = true;
        if gaps.is_empty() {
            outln!("visible gap: no frame watcher data");
        } else {
            let with_gap: Vec<&Gap> = gaps.iter().filter(|g| g.missing > 0).collect();
            let worst = gaps.iter().map(|g| g.ms).fold(0.0, f64::max);
            let missing: usize = gaps.iter().map(|g| g.missing).sum();
            let avg = if with_gap.is_empty() {
                0.0
            } else {
                with_gap.iter().map(|g| g.ms).sum::<f64>() / with_gap.len() as f64
            };
            outln!(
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
        outln!(
            "affinity: {}",
            if affinity_ok { "PASS (WDA_NONE on both windows)" } else { "FAIL" }
        );
        outln!("drop test: {}", if ok { "PASS" } else { "FAIL" });
        if !ok {
            fail_snapshot();
        }
        let errors = self.gfx.gpu.error_count();
        outln!("wgpu validation errors: {errors}");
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

/// How soon a frame that could not be drawn is tried again while a scheme fade is running.
const FADE_RETRY: Duration = Duration::from_millis(16);

/// What a bubble frame attempt owes the scheme cross-fade.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FadeFollowUp {
    /// No fade is running: the bubble is idle again (no timer, no request).
    Nothing,
    /// A frame was drawn and the fade goes on: ask for the next one (the display paces it).
    RedrawNow,
    /// The fade goes on but nothing was drawn (resize in flight, no backdrop, swap chain not
    /// ready): a one-shot deadline, not a spin, so the fade still reaches its end.
    RedrawSoon,
}

fn fade_follow_up(fading: bool, drawn: bool) -> FadeFollowUp {
    match (fading, drawn) {
        (false, _) => FadeFollowUp::Nothing,
        (true, true) => FadeFollowUp::RedrawNow,
        (true, false) => FadeFollowUp::RedrawSoon,
    }
}

/// Top-left of a window that is resized from `old_size` to `new_size` around its centre, the
/// centre being `pos + size / 2` (integer division, as `Running::glass_centre`). The centre
/// stays exactly where it was, so the glass does not move.
fn resized_origin(pos: (i32, i32), old_size: [u32; 2], new_size: [u32; 2]) -> (i32, i32) {
    let centre = (
        pos.0 + (old_size[0] / 2) as i32,
        pos.1 + (old_size[1] / 2) as i32,
    );
    (
        centre.0 - (new_size[0] / 2) as i32,
        centre.1 - (new_size[1] / 2) as i32,
    )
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
    fn resizing_keeps_the_centre_where_it_was() {
        let centre = |pos: (i32, i32), size: [u32; 2]| {
            (pos.0 + (size[0] / 2) as i32, pos.1 + (size[1] / 2) as i32)
        };
        // 496x256 -> 678x438 (appearance 1): 91 px more on every side.
        assert_eq!(resized_origin((100, 50), [496, 256], [678, 438]), (9, -41));
        // Any chain of sizes, odd ones included, leaves the centre exactly where it started.
        let mut pos = (-300, 700); // a monitor to the left of the primary one
        let mut size = [496u32, 256];
        let start = centre(pos, size);
        for next in [[678, 438], [497, 257], [411, 301], [1202, 802], [496, 256], [51, 25]] {
            pos = resized_origin(pos, size, next);
            size = next;
            assert_eq!(centre(pos, size), start, "{next:?}");
        }
        // The same size changes nothing.
        assert_eq!(resized_origin((7, 9), [100, 80], [100, 80]), (7, 9));
        // Back and forth with even sizes returns to the exact start.
        let there = resized_origin((100, 50), [496, 256], [678, 438]);
        assert_eq!(resized_origin(there, [678, 438], [496, 256]), (100, 50));
    }

    #[test]
    fn a_running_fade_always_owes_a_follow_up() {
        // Idle: nothing, whatever happened.
        assert_eq!(fade_follow_up(false, true), FadeFollowUp::Nothing);
        assert_eq!(fade_follow_up(false, false), FadeFollowUp::Nothing);
        // Fading and a frame was drawn: the next frame is requested.
        assert_eq!(fade_follow_up(true, true), FadeFollowUp::RedrawNow);
        // Fading and the frame was skipped (no backdrop, resize in flight): a deadline, so the
        // fade is not stuck, and not an immediate redraw, so it does not spin.
        assert_eq!(fade_follow_up(true, false), FadeFollowUp::RedrawSoon);
    }

    #[test]
    fn a_fade_that_is_never_drawn_still_ends_through_the_follow_up_loop() {
        // The loop of `render_bubble` with every frame skipped: advance, then ask what is owed.
        let t0 = Instant::now();
        let mut s = SchemeState::new(1.0);
        s.measure(0.9);
        s.retarget(settings::SchemeMode::Auto, t0);
        s.measure(0.1);
        s.retarget(settings::SchemeMode::Auto, t0);
        let mut now = t0;
        let mut attempts = 0;
        loop {
            s.advance(now);
            match fade_follow_up(s.animating(), false) {
                FadeFollowUp::Nothing => break,
                FadeFollowUp::RedrawSoon => now += FADE_RETRY,
                FadeFollowUp::RedrawNow => unreachable!("nothing was drawn"),
            }
            attempts += 1;
            assert!(attempts < 100, "the fade never ended");
        }
        assert_eq!(s.value(), 0.0);
        // 250 ms at 16 ms per retry: about 16 attempts, bounded, not a spin.
        assert!((14..=18).contains(&attempts), "{attempts}");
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
