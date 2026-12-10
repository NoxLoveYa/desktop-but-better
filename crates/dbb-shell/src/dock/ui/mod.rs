//! The dock's state and handlers (docs/shell-design.md 6.1): ties the app model, the icon cache, the animator, the
//! input rules and the `GlassWindow` together. [`DockUi`] is owned by `app.rs`, which routes the `wm::*` messages to
//! [`DockUi::on_message`] and calls [`DockUi::layout`] where it used to call `placement::layout`.
//!
//! # One dock or one per monitor
//!
//! `dock.monitor = all` puts a dock on every monitor. [`DockUi`] holds what they share, computed once: the one frame
//! clock, the icon cache, the running apps and the items list ([`Shared`]); and one [`View`] per dock bar: the geometry
//! of its monitor, its animations (spring, press, bounce, slide), hover, label, drag and input region. A view is made
//! on the first layout of its bar and dropped with it ([`DockUi::forget`]). Everything a view does to the items (the
//! drop of a drag writes `dock.pinned`) goes through `Shared`; the other views copy the new items on their next step
//! ([`DockUi::sync_views`]), so a reorder on any dock shows on all of them.
//!
//! # Frames
//!
//! Mouse moves and model changes only set **numbers**: per icon a target value (a spring in the [`Animator`]), a press
//! tween, a bounce. The animator holds the frame clock while any of them runs; each frame message calls
//! [`DockUi::on_frame`], which advances the animations, lays the frame out from their values ([`layout::frame_into`]),
//! sets the glass and the quads and calls `GlassWindow::draw`: sprite and overlay change in the same turn (S1a-2). The
//! sprite stays at the widest size (`set_glass_bounds`) and only its clip follows. Text and icons are prepared before
//! the tick: the label is rasterised when the hover changes, an icon when its image arrives. With
//! `AnimationsEnabled` off, or no clock, the animator jumps to the end values and the handlers draw at once. One frame
//! message advances every dock's animator that runs and draws only those docks.

mod dock_hide;
mod dock_ui;
mod dropping;
mod extras;
mod frame;
mod hide;
mod icons;
mod pointer;
mod preview;
mod shared;
mod slide;
mod special;
mod strip;
mod tick;
mod view;

pub use extras::Request;
pub(crate) use shared::launch_done;
use shared::{Drag, Label, Shared, Slide};

use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Duration, Instant};

use dbb_config::{Dock, FpsRatio};
use dbb_win::frame_clock::FrameClock;
use dbb_win::ole::{DropReg, SharedZones};
use windows::Win32::{
    Foundation::{HWND, LPARAM},
    UI::WindowsAndMessaging::IsWindow,
};

use super::autohide::Machine;
use super::items::{self, Slot};
use super::layout::{Frame, Kind, Pose};
use super::trigger::Trigger;
use super::{input, Geometry};
use crate::anim::{AnimId, Animator, ClockControl, FrameLimit};
use crate::bar::window::BarWindow;
use crate::bar::Rect;

/// The animated values of one icon, in the low two bits of its [`AnimId`].
const SCALE: u64 = 0;
const PRESS: u64 = 1;
const BOUNCE: u64 = 2;
/// The sideways offset of a pinned icon from its place while icons are reordered (px).
const SHIFT: u64 = 3;
/// The run that holds the frame clock while a pinned icon is dragged (`Anim::Hold`; cancelled by `View::end_drag`).
const DRAG: AnimId = AnimId(0x4452_4147_5F52_554E);
/// The slide between monitors (W13): 0 at rest, 1 when the window is just below the monitor's bottom edge.
const SLIDE: AnimId = AnimId(0x534C_4944_455F_5731);
/// The slide of an auto-hiding dock (`dock.space = autohide`): 1 when hidden below the monitor's bottom edge, 0 when shown.
const HIDE: AnimId = AnimId(0x4849_4445_5F41_5554);

/// A leave timer that fires this much early still counts as due (`SetTimer` is not exact to the millisecond).
const TIMER_SLACK: Duration = Duration::from_millis(20);

fn anim_id(hash: u64, kind: u64) -> AnimId {
    AnimId((hash & !3) | kind)
}

/// The frame clock, or nothing when it could not be made (the animators are then off: values jump). One for all docks:
/// every dock's animator holds it while it runs (the clock counts the holds).
#[derive(Clone)]
struct Clock(Rc<Option<FrameClock>>);

impl ClockControl for Clock {
    fn acquire(&self) {
        if let Some(c) = &*self.0 {
            c.acquire();
        }
    }
    fn release(&self) {
        if let Some(c) = &*self.0 {
            c.release();
        }
    }
    fn ack(&self, lparam: LPARAM) -> bool {
        (*self.0).as_ref().is_none_or(|c| c.ack(lparam))
    }
}

/// The docks: what they share and one view per dock bar. Owned by `app.rs`, which keeps the bars (`BarWindow`) and
/// hands them in; a view finds its bar by window handle.
pub struct DockUi {
    app_hwnd: isize,
    clock: Clock,
    shared: Shared,
    views: Vec<View>,
    /// `UISettings.AnimationsEnabled` (the views made later start with it).
    animations: bool,
    /// `motion.speed` (the views made later start with it).
    speed: f32,
    /// `motion.fps_ratio`: each dock's frames per second as a share of its monitor's refresh rate.
    fps_ratio: FpsRatio,
    /// `--show-label`: the item whose label every dock shows without a hover.
    dev_label: Option<usize>,
    /// When the one leave timer of the auto-hiding docks is set to fire (`sync_timer`), `None` when it is not set.
    timer_at: Option<Instant>,
    /// The icon sizes the docks asked the shared cache for at the last `retain_icons`.
    icon_sizes: Vec<u32>,
    /// When the one timer of the hover preview is set to fire (`sync_preview_timer`), `None` when it is not set.
    preview_timer_at: Option<Instant>,
}

/// Does what a click on the Start button asks: the top bar's own paths (the post of `SC_TASKLIST` with the Win key as
/// the fallback; Win+X as input). Only called from the user's click on the button.
fn run_start(action: items::StartAction, monitor: Rect) {
    match action {
        items::StartAction::OpenStart => crate::top_bar::open_start(Some(monitor)),
        items::StartAction::PowerMenu => crate::top_bar::open_power_menu(),
    }
}

/// The window `h` still exists.
fn window_exists(h: isize) -> bool {
    // SAFETY: a plain call with a handle by value; a stale handle fails.
    unsafe { IsWindow(Some(HWND(h as *mut _))) }.as_bool()
}

/// The view of the bar `bar` and that bar, for every view that has one.
fn each(views: &mut [View], bars: &mut [BarWindow], mut f: impl FnMut(&mut View, &mut BarWindow)) {
    for v in views {
        if let Some(b) = bars.iter_mut().find(|b| b.hwnd() == v.bar) {
            f(v, b);
        }
    }
}

/// One dock: its monitor, window, animations and input.
struct View {
    app_hwnd: isize,
    animator: Animator<Clock>,
    /// The frame-rate limit of this dock's monitor (`motion.fps_ratio`), set by `DockUi` before each frame.
    limit: FrameLimit,
    settings: Dock,
    /// The accent colour for `dock.indicator_color = accent` (`Shared::accent`, taken at each layout).
    accent: [f32; 3],
    slots: Vec<Slot>,
    kinds: Vec<Kind>,
    geom: Option<Geometry>,
    dpi: u32,
    /// The DPI of the monitor itself, without `dock.scale` (the reveal zone is logical pixels of the screen).
    mon_dpi: u32,
    /// The strip the window sits in (monitor width, `strip_thickness` tall), once placed.
    strip: Option<Rect>,
    /// The bar window the content was set up for; a new one starts from scratch.
    bar: isize,
    input_hwnd: u32,
    state: input::State,
    /// Cursor x relative to the centre of the glass.
    cursor_dx: f32,
    frame: Frame,
    poses: Vec<Pose>,
    /// The animated value each slot aims at (see `magnify`).
    target_a: Vec<f32>,
    scratch: Vec<f32>,
    has_image: Vec<bool>,
    /// Images in the window may belong to other slots now: clear them and set again.
    images_stale: bool,
    icon_px: u32,
    /// How many slots the last frame drew.
    drawn: usize,
    bouncing: HashSet<u64>,
    label: Option<Label>,
    /// While the cursor is on the dock: where input is taken (window pixels).
    hover_bounds: Option<(i32, i32, i32, i32)>,
    effects: Vec<input::Effect>,
    /// A pinned icon is being dragged.
    drag: Option<Drag>,
    /// The rectangle of the monitor the dock is on (its slide ends at the bottom edge).
    monitor: Rect,
    /// Where the window is on its way off the monitor (see `placement::slid`); 0 at rest.
    slide_f: f32,
    slide: Option<Slide>,
    /// A slide started or ended since the app last asked ([`DockUi::take_slide_changed`]).
    slide_changed: bool,
    /// `--show-label`: the item whose label shows without a hover.
    dev_label: Option<usize>,
    /// `dock.space = autohide`: the rule that hides and reveals the dock; `None` in the other modes.
    ah: Option<Machine>,
    /// How far down the dock is for the hiding (1 hidden, 0 shown); the slide between monitors has its own `slide_f`.
    hide_f: f32,
    /// Where the cursor was (screen pixels) when the slide to hidden started: a move of the input window to this very
    /// point while it hides is the system's (the window moved under a cursor at rest), not the user's.
    hide_cursor: Option<(i32, i32)>,
    /// The 1 px window that reveals the dock; exists whenever `ah` does.
    trigger: Option<Trigger>,
    /// The cursor is on the trigger window.
    trigger_over: bool,
    /// A menu of this dock is open (set at the right click, cleared when the popup closes).
    menu_held: bool,
    /// The hash of the icon of this dock whose hover preview is open (or asked for): its label is hidden, and an
    /// auto-hiding dock stays up.
    preview_hash: Option<u64>,
    /// When the dock hides if nothing changes (the leave timer); see `DockUi::sync_timer`.
    leave_at: Option<Instant>,
    /// A fullscreen app runs on the dock's monitor: no trigger there.
    fullscreen: bool,
    /// Start (or search) is open on the dock's monitor: an auto-hiding dock is up (`autohide::Machine::start_open`).
    start_here: bool,
    /// Why the dock is held up for [`View::start_here`] (Start, the launcher, the cursor on a game monitor), for the log.
    start_why: &'static str,
    /// The drop target of the input window (`dock::drop`); `None` while OLE is not up.
    input_drop: Option<DropReg>,
    /// What the input window's drop target answers (the Recycle Bin's zone), written at each layout.
    zones: SharedZones,
    /// A drag is over the input window (0) or the trigger window (1): the autohide rule counts it as the cursor.
    drag_over: [bool; 2],
}

#[cfg(test)]
mod tests;
