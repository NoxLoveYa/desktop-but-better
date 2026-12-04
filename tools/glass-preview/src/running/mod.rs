//! The running app: the windows, the GPU state, the backdrop and the settings, and what the event
//! loop does with them.
//!
//! `Running` is defined here, so the child files can use its private fields. Each child adds one
//! area of its behaviour in an `impl Running` block: startup, backdrop refresh, live capture,
//! applying settings, the bubble and the panel windows, the timers, and the self-tests.

mod apply;
mod bubble;
mod live;
mod panel_window;
mod refresh;
mod schedule;
mod selftest;
mod startup;

pub(crate) use selftest::snapshot::SNAPSHOT_FAILED;

use std::{sync::Arc, time::Instant};

use dbb_glass::{SchemeState, Shape};
use dbb_win::{
    monitor::{monitor_at, MonitorInfo},
    surface::WindowSurface,
    window::HideMethod,
};
use winit::{
    event_loop::{ActiveEventLoop, EventLoopProxy},
    window::Window,
};

use crate::{
    app::{quit, UserEvent},
    capture::{Capture, Region, Snapshotter},
    cli::DropStyle,
    gfx::{self, stage_px, window_size, Gfx, PresentInfo, Scene},
    input_window::InputWindow,
    panel::{PanelStats, RefreshStats},
    running::{
        refresh::RectHistory,
        selftest::{
            click::ClickAudit,
            drop_test::DropTest,
            snapshot::{fail_snapshot, Snapshot},
        },
    },
    settings::{Card, Settings},
    win,
};

struct Drag {
    /// Cursor offset from the window's top-left corner when the button went down.
    grab: (i32, i32),
    /// The window actually moved (a plain click does not refresh the backdrop).
    moved: bool,
}

pub(crate) struct Bubble {
    pub(crate) window: Arc<Window>,
    surf: WindowSurface,
    scene: Scene,
    drag: Option<Drag>,
}

pub(crate) struct PanelWin {
    pub(crate) window: Arc<Window>,
    surf: WindowSurface,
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

pub(crate) struct Running {
    proxy: EventLoopProxy<UserEvent>,
    gfx: Gfx,
    pub(crate) bubble: Bubble,
    /// Invisible, glass-shaped: takes the drag, wheel and keys; the bubble itself is
    /// click-through (see `dbb_win::hit_test`).
    pub(crate) input: InputWindow,
    pub(crate) panel: PanelWin,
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

impl Running {
    /// Top-left of the bubble's client area on the virtual desktop.
    pub(super) fn window_pos(&self) -> (i32, i32) {
        self.bubble
            .window
            .inner_position()
            .map(|p| (p.x, p.y))
            .unwrap_or((0, 0))
    }

    pub(super) fn window_size(&self) -> [u32; 2] {
        let s = self.bubble.window.inner_size();
        [s.width, s.height]
    }

    pub(super) fn glass_centre(&self) -> (i32, i32) {
        let (x, y) = self.window_pos();
        let [w, h] = self.window_size();
        (x + (w / 2) as i32, y + (h / 2) as i32)
    }

    pub(super) fn monitor_now(&self) -> Option<MonitorInfo> {
        let (cx, cy) = self.glass_centre();
        monitor_at(cx, cy)
    }

    pub(super) fn region_on(&self, monitor: &MonitorInfo) -> Region {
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
    pub(super) fn stage_line(&self) -> String {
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
    pub(super) fn sync_bubble_size(&mut self) -> bool {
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
    pub(super) fn place_bubble(&mut self, pos: (i32, i32), size: Option<[u32; 2]>) {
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
    pub(super) fn follow_input_window(&mut self) {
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

    pub(super) fn affinity_line(&self, when: &str) -> String {
        format!(
            "display affinity ({when}): bubble={} panel={}",
            win::display_affinity(&self.bubble.window),
            win::display_affinity(&self.panel.window)
        )
    }

    pub(super) fn failure_exit(&mut self, el: &ActiveEventLoop, msg: String) {
        fail_snapshot();
        quit(el, format_args!("self-test failure: {msg}"));
    }
}
