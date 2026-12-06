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

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use dbb_config::{Dock, DockMonitor, HoverEffect, Pin};
use dbb_glass::{Alpha, RectF};
use dbb_win::frame_clock::{Frame as ClockFrame, FrameClock, FrameClockOptions};
use dbb_win::glyph::{self, Glyph};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::{
        Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT, VK_ESCAPE},
        WindowsAndMessaging::{IsWindow, KillTimer, PostMessageW, SetTimer},
    },
};

use super::autohide::{self, Machine};
use super::dodge;
use super::items::{self, Item, Slot};
use super::layout::{self, Frame, Kind, Pose};
use super::menus::{self, Anchor, Request};
use super::render::{self, Drawing, LABEL_SLOT};
use super::reorder::{self, Strip};
use super::start_gate::{self, LabelStep};
use super::trigger::Trigger;
use super::{geometry, input, magnify, placement, window_rect, wm, Geometry, FILM};
use crate::actions::reorder_app;
use crate::anim::{
    Anim, AnimId, Animator, ClockControl, Curve, Magnify, PRESS_DURATION, REORDER_DURATION,
};
use crate::appbar::Placed;
use crate::apps::icons::{IconCache, Notify};
use crate::apps::launch::{self, AppWindow};
use crate::apps::pending;
use crate::apps::{AppId, AppInfo, Delta, Model, Tracker};
use crate::bar::window::BarWindow;
use crate::bar::{scale, Piece, Rect};
use crate::glass_window::{self, GlassWindow};
use crate::monitors::MonitorDesc;

/// The animated values of one icon, in the low two bits of its [`AnimId`].
const SCALE: u64 = 0;
const PRESS: u64 = 1;
const BOUNCE: u64 = 2;
/// The sideways offset of a pinned icon from its place while icons are reordered (px).
const SHIFT: u64 = 3;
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

/// The hovered icon's label.
struct Label {
    slot: usize,
    size: [f32; 2],
}

/// The label's look or its on/off switch differs between two settings.
fn label_changed(a: &Dock, b: &Dock) -> bool {
    (
        a.label,
        a.label_weight,
        a.label_px,
        a.label_shadow,
        a.label_style,
        a.label_offset_px,
    ) != (
        b.label,
        b.label_weight,
        b.label_px,
        b.label_shadow,
        b.label_style,
        b.label_offset_px,
    )
}

/// A pinned icon being dragged to another place (`reorder`).
struct Drag {
    /// Its slot.
    item: usize,
    /// The place it would drop at now.
    to: usize,
    /// How far it is from its place, from the cursor.
    dx: f32,
    /// The offsets the other pinned icons slide to for `to` (one per pinned slot).
    targets: Vec<f32>,
    /// Keys of the pinned items when the drag began: the drop reorders `dock.pinned` only while it still gives these.
    keys: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlidePhase {
    /// Down off the monitor the dock is on.
    Out,
    /// Up onto the monitor it moved to.
    In,
}

/// The dock's move to another monitor (docs/visual-design.md 6): slide down off the old one, move the reservation and
/// the window to the new one below its edge, slide up. A frame message at a time (`step_slide`).
struct Slide {
    phase: SlidePhase,
    /// The device the dock was on.
    from: String,
    to: MonitorDesc,
}

/// Why a slide ends where the dock stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SlideEnd {
    /// The dock is no longer in `follow` (the dock count is not the slide's to change).
    ModeChanged,
    /// A layout came for another monitor than the one the slide expects.
    MonitorChanged,
    /// The target monitor is gone (unplugged).
    TargetGone,
}

impl SlideEnd {
    fn cause(self) -> &'static str {
        match self {
            Self::ModeChanged => "the dock monitor mode changed",
            Self::MonitorChanged => "the layout is for another monitor",
            Self::TargetGone => "the target monitor is gone",
        }
    }
}

/// What a slide is checked against.
#[derive(Clone, Copy)]
enum SlideCheck<'a> {
    /// A layout for the monitor `device`: the slide expects the old one while it slides out, the new one after.
    Layout(&'a str),
    /// A step below the old monitor's edge: the current monitors; the target must still be among them.
    Step(&'a [MonitorDesc]),
}

/// Whether a slide from `from` to `to` in `phase` ends now, and why. The mode is checked first.
fn slide_end(
    mode: DockMonitor,
    phase: SlidePhase,
    from: &str,
    to: &str,
    check: SlideCheck,
) -> Option<SlideEnd> {
    if mode != DockMonitor::Follow {
        return Some(SlideEnd::ModeChanged);
    }
    match check {
        SlideCheck::Layout(device) => {
            let expected = if phase == SlidePhase::Out { from } else { to };
            (device != expected).then_some(SlideEnd::MonitorChanged)
        }
        SlideCheck::Step(monitors) => (phase == SlidePhase::Out
            && !monitors.iter().any(|m| m.device == to))
        .then_some(SlideEnd::TargetGone),
    }
}

/// Launches that succeeded and wait for the UI thread to tell the tracker.
static LAUNCHED: Mutex<Vec<AppId>> = Mutex::new(Vec::new());

fn take_launched() -> Vec<AppId> {
    std::mem::take(&mut *LAUNCHED.lock().unwrap_or_else(|e| e.into_inner()))
}

/// The closure for `launch::run`: runs on the launch thread, posts [`wm::LAUNCHED`] after a success.
fn launch_done(
    id: Option<AppId>,
    app: isize,
    ids: Vec<AppId>,
) -> impl FnOnce(Result<(), String>) + Send + 'static {
    move |result| match result {
        Ok(()) => {
            if let Some(id) = id {
                LAUNCHED.lock().unwrap_or_else(|e| e.into_inner()).push(id);
                // SAFETY: a plain call; a window that is gone makes it fail, which is fine.
                let _ = unsafe {
                    PostMessageW(
                        Some(HWND(app as *mut _)),
                        wm::LAUNCHED,
                        WPARAM(0),
                        LPARAM(0),
                    )
                };
            }
        }
        Err(e) => {
            log::warn!("launch failed: {e}");
            // Nothing was started: no window will come to be raised.
            pending::cancel(&ids);
        }
    }
}

/// The pixel size icons are asked for: the largest an icon gets drawn, so a magnified icon stays sharp.
pub fn icon_request_px(g: &Geometry) -> u32 {
    let top = match g.effect {
        HoverEffect::Magnify => g.scale,
        HoverEffect::Grow => 1.0 + layout::GROW,
        _ => 1.0,
    };
    ((g.params.icon * top).ceil() as u32).clamp(16, 256)
}

/// What every dock shares, computed once: the icon cache, the settings the items come from, the running apps and the
/// items built from them.
struct Shared {
    icons: IconCache,
    settings: Dock,
    /// The running apps, from the model.
    apps: Vec<AppInfo>,
    /// The Start button (when `dock.start_button`), pinned apps, divider, running apps.
    slots: Vec<Slot>,
    /// A drag was dropped in a new order: the other docks have not seen it yet.
    reordered: bool,
    /// A slide ended before its time (mode change, target gone): where follow thinks the dock is may be wrong.
    slide_cut: bool,
    /// The foreground window and the front window of every monitor as `app.rs` last read them (`dodge::read`): what an
    /// auto-hiding dock judges its cover by.
    front: dodge::Fronts,
}

impl Shared {
    fn rebuild(&mut self) {
        self.slots = items::with_start(
            items::build(
                &self.settings.pinned,
                &self.apps,
                self.settings.show_running,
            ),
            self.settings.start_button,
        );
    }

    /// A new reading of the fronts: `true` when the docks have to judge it again. A `Keep` foreground says nothing about
    /// the focus (the last real reading stays, and with it the verdict a dock switched into the mode later starts from),
    /// but its front windows of the monitors are news (a window closed from a dock menu while a menu of ours has the
    /// focus), and the same reading twice changes nothing.
    fn take_front(&mut self, front: dodge::Fronts) -> bool {
        self.take_front_with(front, window_exists)
    }

    /// [`take_front`](Self::take_front) with the test for "this window still exists" given (the tests have no window).
    /// The stored foreground is dropped, as a `Clear` focus that is nowhere, when its window is gone: it was closed
    /// while a window of ours had the focus, and its frame must not go on covering a dock.
    fn take_front_with(&mut self, front: dodge::Fronts, exists: impl Fn(isize) -> bool) -> bool {
        if front.foreground == dodge::Front::Keep {
            // Before the first real reading the docks have nothing to judge.
            if self.front.foreground == dodge::Front::Keep {
                return false;
            }
            let mut changed = false;
            if self.front.window != 0 && !exists(self.front.window) {
                self.front.foreground = dodge::Front::Clear;
                self.front.window = 0;
                self.front.clear_at = None;
                changed = true;
            }
            if front.behind != self.front.behind {
                self.front.behind = front.behind;
                changed = true;
            }
            return changed;
        }
        if front == self.front {
            return false;
        }
        self.front = front;
        true
    }

    /// The drop of a drag: `pins` are the order that was saved.
    fn set_pins(&mut self, pins: Vec<Pin>) {
        self.settings.pinned = pins;
        self.rebuild();
        self.reordered = true;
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
    /// `--show-label`: the item whose label every dock shows without a hover.
    dev_label: Option<usize>,
    /// When the one leave timer of the auto-hiding docks is set to fire (`sync_timer`), `None` when it is not set.
    timer_at: Option<Instant>,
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
    settings: Dock,
    slots: Vec<Slot>,
    kinds: Vec<Kind>,
    geom: Option<Geometry>,
    dpi: u32,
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
    /// The 1 px window that reveals the dock; exists whenever `ah` does.
    trigger: Option<Trigger>,
    /// The cursor is on the trigger window.
    trigger_over: bool,
    /// A menu of this dock is open (set at the right click, cleared when the popup closes).
    menu_held: bool,
    /// When the dock hides if nothing changes (the leave timer); see `DockUi::sync_timer`.
    leave_at: Option<Instant>,
    /// A fullscreen app runs on the dock's monitor: no trigger there.
    fullscreen: bool,
}

impl DockUi {
    /// `app_hwnd`: the app window that receives the dock's messages.
    pub fn new(app_hwnd: isize) -> Self {
        let clock = match FrameClock::new(
            HWND(app_hwnd as *mut _),
            wm::FRAME,
            FrameClockOptions::default(),
        ) {
            Ok(c) => Some(c),
            Err(e) => {
                log::warn!("dock frame clock: {e}; the dock animates without frames (values jump)");
                None
            }
        };
        glass_window::set_input_message(wm::INPUT);
        Self {
            app_hwnd,
            clock: Clock(Rc::new(clock)),
            shared: Shared {
                icons: IconCache::new(Notify {
                    hwnd: app_hwnd,
                    msg: wm::ICONS,
                }),
                settings: Dock::default(),
                apps: Vec::new(),
                slots: Vec::new(),
                reordered: false,
                slide_cut: false,
                front: dodge::Fronts::default(),
            },
            views: Vec::new(),
            animations: true,
            dev_label: None,
            timer_at: None,
        }
    }

    /// `--show-label <item>`: the docks made from now on show that item's label without a hover.
    pub fn set_dev_label(&mut self, item: Option<usize>) {
        self.dev_label = item;
    }

    /// Before the docks are laid out (once per pass, whatever their number): the settings and the apps the items come
    /// from, and the items built from them.
    pub fn prepare(&mut self, settings: &Dock, model: Option<&Model>) {
        self.shared.settings = settings.clone();
        if let Some(m) = model {
            self.shared.apps = m.apps();
        }
        self.shared.rebuild();
    }

    /// Reserves the strip of `bar`, sizes and places its window for the items and settings of [`DockUi::prepare`], and
    /// draws. Everything is laid out at the monitor's DPI times `dock.scale` (`bar::ui_dpi`). Called for every dock on
    /// every relayout (settings, monitor, explorer); the first call of a bar makes its view.
    pub fn layout(&mut self, bar: &mut BarWindow, monitor: &MonitorDesc) -> Placed {
        let at = match self.views.iter().position(|v| v.bar == bar.hwnd()) {
            Some(i) => i,
            None => {
                self.views.push(View::new(
                    self.app_hwnd,
                    self.clock.clone(),
                    self.animations,
                    bar,
                ));
                self.views.last_mut().expect("just pushed").dev_label = self.dev_label;
                self.views.len() - 1
            }
        };
        let placed = self.views[at].layout(&mut self.shared, bar, monitor);
        self.retain_icons();
        self.sync_timer();
        placed
    }

    /// The bar is going away: its view goes with it.
    pub fn forget(&mut self, bar: isize) {
        if let Some(i) = self.views.iter().position(|v| v.bar == bar) {
            // A drag in the bar that goes: its Esc hot key goes too.
            let _ = self.views.remove(i).end_drag(false);
        }
        self.retain_icons();
        self.sync_timer();
    }

    // --- autohide ------------------------------------------------------------------------------------------------

    /// The one leave timer of the auto-hiding docks is set for the earliest `leave_at` of any dock, or killed when none
    /// has one. Called after everything that can change a `leave_at`; cheap when nothing did.
    fn sync_timer(&mut self) {
        let next = self.views.iter().filter_map(|v| v.leave_at).min();
        if next == self.timer_at {
            return;
        }
        self.timer_at = next;
        let hwnd = Some(HWND(self.app_hwnd as *mut _));
        match next {
            Some(at) => {
                let ms = at
                    .saturating_duration_since(Instant::now())
                    .as_millis()
                    .clamp(1, u128::from(u32::MAX)) as u32;
                // SAFETY: our own window and timer id; setting the same id again restarts it.
                unsafe { SetTimer(hwnd, wm::TIMER_AUTOHIDE, ms, None) };
            }
            // SAFETY: as above; killing a timer that is not set fails, which is fine.
            None => unsafe {
                let _ = KillTimer(hwnd, wm::TIMER_AUTOHIDE);
            },
        }
    }

    /// The dock `bar` is not at rest on the screen: it slides to another monitor, or hides, or slides in or out of its
    /// place (`dock.space = autohide`). Its refraction source is paused then.
    pub fn is_paused(&self, bar: &BarWindow) -> bool {
        self.sliding_to(bar).is_some()
            || self
                .views
                .iter()
                .find(|v| v.bar == bar.hwnd())
                .is_some_and(|v| v.ah.is_some_and(|m| !m.is_settled_shown()))
    }

    /// A front window changed, moved, hid, showed or went away (`dodge::read`): every auto-hiding dock judges whether
    /// the front window of its own monitor covers its glass and hides or comes back accordingly (after the leave time,
    /// see `autohide`).
    pub fn set_front(&mut self, bars: &mut [BarWindow], front: dodge::Fronts) {
        if !self.shared.take_front(front) {
            return;
        }
        let front = &self.shared.front;
        each(&mut self.views, bars, |v, b| v.sync_cover(b, front));
        self.sync_timer();
    }

    /// A fullscreen app runs (or stopped running) on the monitor of dock `bar`: its reveal trigger is not there.
    pub fn set_fullscreen(&mut self, bar: &mut BarWindow, on: bool) {
        if let Some(v) = self.views.iter_mut().find(|v| v.bar == bar.hwnd()) {
            if v.fullscreen != on {
                v.fullscreen = on;
                v.sync_trigger();
                // A trigger that is hidden is not under the cursor.
                v.trigger_over &= !on;
                v.sync_over(bar);
            }
            // Next to `bar.set_topmost`: the trigger goes back on top of the topmost windows too.
            if !on {
                if let Some(t) = &v.trigger {
                    t.raise();
                }
            }
        }
        self.sync_timer();
    }

    /// The menu the dock asked for did not open: no popup will tell when it closes.
    pub fn menu_closed(&mut self, bars: &mut [BarWindow]) {
        // Read once: the menu had the mouse, so a dock may not have heard the cursor leave (no input is sent).
        let cursor = dbb_win::input::cursor_pos();
        let sh = &mut self.shared;
        each(&mut self.views, bars, |v, b| {
            v.menu_held = false;
            if v.state.inside && !v.cursor_on_glass(b, cursor) {
                v.on_mouse(
                    sh,
                    b,
                    input::Mouse {
                        kind: input::Kind::Leave,
                        x: 0.0,
                        y: 0.0,
                    },
                );
            }
            v.sync_hold(b);
        });
        self.sync_timer();
    }

    /// The Start menu opened or closed (`was_open` to `open`): it is drawn above the dock's label, so a shown label goes
    /// while Start is open and the label of the icon under the cursor returns when it closes (`start_gate`).
    pub fn start_changed(&mut self, bars: &mut [BarWindow], was_open: bool, open: bool) {
        each(&mut self.views, bars, |v, b| {
            let step = start_gate::label_step(was_open, open, v.label.is_some(), v.state.hover);
            let hover = match step {
                LabelStep::Keep => return,
                LabelStep::Hide => None,
                LabelStep::Show(i) => Some(i),
            };
            v.set_hover(b.glass(), hover);
            if !v.animator.is_animating() {
                v.render(b.glass());
            }
        });
    }

    /// The icon cache keeps the pixel sizes the docks draw (monitors with another scale ask for another size).
    fn retain_icons(&mut self) {
        let sizes: Vec<u32> = self
            .views
            .iter()
            .map(|v| v.icon_px)
            .filter(|&px| px != 0)
            .collect();
        // No view (dock disabled): nothing is drawn, so nothing stays cached.
        if sizes.is_empty() && !self.views.is_empty() {
            return;
        }
        self.shared.icons.retain_px(&sizes);
    }

    /// The device the dock `bar` is moving to while it slides, `None` at rest (`follow` has the one dock).
    pub fn sliding_to(&self, bar: &BarWindow) -> Option<&str> {
        self.views
            .iter()
            .find(|v| v.bar == bar.hwnd())
            .and_then(View::sliding_to)
    }

    /// `follow`: moves the one dock to monitor `to` (see [`View::move_to`]).
    pub fn move_to(&mut self, bar: &mut BarWindow, to: &MonitorDesc) {
        if let Some(v) = self.views.iter_mut().find(|v| v.bar == bar.hwnd()) {
            v.move_to(&mut self.shared, bar, to);
        }
    }

    /// Every dock but the one that changed the items takes them (a reorder shows on all docks).
    fn sync_views(&mut self, bars: &mut [BarWindow]) {
        let sh = &mut self.shared;
        each(&mut self.views, bars, |v, b| v.apps_changed(sh, b));
        self.retain_icons();
        // A hold that ended with the items changes the leave timer.
        self.sync_timer();
    }

    /// Esc during a drag (or any other cancel from outside): the dragged icon slides back.
    pub fn cancel_drag(&mut self, bars: &mut [BarWindow]) {
        each(&mut self.views, bars, |v, b| v.cancel_drag(b));
        self.sync_timer();
    }

    /// `UISettings.AnimationsEnabled`. Off: running animations end where they were going (every dock; a slide runs
    /// through its phases at once).
    pub fn set_animations(&mut self, bars: &mut [BarWindow], monitors: &[MonitorDesc], on: bool) {
        self.animations = on;
        let on = on && self.clock.0.is_some();
        let sh = &mut self.shared;
        each(&mut self.views, bars, |v, b| {
            v.set_animations(sh, b, monitors, on)
        });
        self.sync_timer();
    }

    /// A slide ended before its time since the last call (see [`Shared::slide_cut`]): the caller tells follow where
    /// the dock really is.
    pub fn take_slide_cut(&mut self) -> bool {
        std::mem::take(&mut self.shared.slide_cut)
    }

    /// A slide (to another monitor, or the hiding of an auto-hiding dock) started or ended (for any reason) since the
    /// last call: the app brings the refraction of the docks up to date (the source is paused for the slide and made
    /// again for the monitor the dock ended on).
    pub fn take_slide_changed(&mut self) -> bool {
        self.views
            .iter_mut()
            .fold(false, |any, v| std::mem::take(&mut v.slide_changed) | any)
    }

    /// The look (scheme, theme) changed: the text and indicator colours follow it.
    pub fn on_look(&mut self, bars: &mut [BarWindow]) {
        each(&mut self.views, bars, |v, b| v.render(b.glass()));
    }

    /// [`on_look`](Self::on_look) for the docks whose window is in `only` (the scheme that follows the backdrop is per
    /// window).
    pub fn on_look_of(&mut self, bars: &mut [BarWindow], only: &[isize]) {
        each(&mut self.views, bars, |v, b| {
            if only.contains(&b.hwnd()) {
                v.render(b.glass());
            }
        });
    }

    /// A mouse message of an input window that the top bars did not take (`app.rs` resolves the coalesced move):
    /// `window` is the input window, `msg` the mouse message, `lparam` its position. The dock that owns the window
    /// takes it.
    pub fn on_forwarded(&mut self, bars: &mut [BarWindow], window: u32, msg: u32, lparam: isize) {
        let Some(m) = input::decode(msg, lparam) else {
            return;
        };
        let sh = &mut self.shared;
        each(&mut self.views, bars, |v, b| {
            if v.input_hwnd == window {
                v.on_mouse(sh, b, m);
            }
        });
        // The drop of a drag changed the items (and `dock.pinned`): the other docks follow.
        if std::mem::take(&mut self.shared.reordered) {
            self.sync_views(bars);
        }
        self.sync_timer();
    }

    /// Everything the dock hears: `wm::*` messages. Returns what the tracker changed, so the top bar can follow
    /// `Delta::front` from the same turn.
    pub fn on_message(
        &mut self,
        bars: &mut [BarWindow],
        monitors: &[MonitorDesc],
        tracker: &mut Option<Tracker>,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> Delta {
        match msg {
            wm::FRAME => {
                self.on_frame(bars, monitors, wparam, lparam);
                self.sync_timer();
                Delta::default()
            }
            wm::TRIGGER => {
                // The cursor entered or left a reveal trigger.
                let over = lparam == 1;
                each(&mut self.views, bars, |v, b| {
                    if v.trigger
                        .as_ref()
                        .is_some_and(|t| t.hwnd() == wparam as isize)
                    {
                        v.trigger_over = over;
                        v.sync_over(b);
                    }
                });
                self.sync_timer();
                Delta::default()
            }
            wm::AUTOHIDE => {
                // The leave timer: the docks whose time came hide.
                // SAFETY: our own window and timer id.
                let _ =
                    unsafe { KillTimer(Some(HWND(self.app_hwnd as *mut _)), wm::TIMER_AUTOHIDE) };
                self.timer_at = None;
                let due = Instant::now() + TIMER_SLACK;
                each(&mut self.views, bars, |v, b| v.leave_due(b, due));
                self.sync_timer();
                Delta::default()
            }
            wm::POPUP_CLOSED => {
                // A popup that follows another one at once (a pick that opens a popover; its request is still on the
                // way to the app window) keeps the hold.
                if !crate::popup::is_open() && !crate::popover::has_pending() {
                    self.menu_closed(bars);
                }
                Delta::default()
            }
            wm::APPS => self.tracker_step(bars, tracker, Tracker::process),
            wm::TIMER => {
                // SAFETY: our own window and timer id.
                let _ =
                    unsafe { KillTimer(Some(HWND(self.app_hwnd as *mut _)), wm::TIMER_STARTING) };
                self.tracker_step(bars, tracker, Tracker::on_deadline)
            }
            wm::TASKBAR => self.tracker_step(bars, tracker, Tracker::on_taskbar_created),
            wm::LAUNCHED => {
                let mut delta = Delta::default();
                for id in take_launched() {
                    delta.merge(self.tracker_step(bars, tracker, |t| t.launched(id)));
                }
                delta
            }
            wm::ICONS => {
                if !self.shared.icons.pump().is_empty() {
                    let sh = &mut self.shared;
                    each(&mut self.views, bars, |v, b| v.on_icons(sh, b));
                }
                Delta::default()
            }
            _ => Delta::default(),
        }
    }

    /// One frame of the shared clock: acknowledged once, then every dock that animates advances and draws; the others
    /// do nothing.
    fn on_frame(
        &mut self,
        bars: &mut [BarWindow],
        monitors: &[MonitorDesc],
        wparam: usize,
        lparam: isize,
    ) {
        if !self.clock.ack(LPARAM(lparam)) {
            // An older frame than the latest posted, arriving late: the newer one draws.
            return;
        }
        let target = ClockFrame::from_message(WPARAM(wparam), LPARAM(lparam)).target;
        let sh = &mut self.shared;
        each(&mut self.views, bars, |v, b| {
            if v.animator.is_animating() {
                v.on_frame(sh, b, monitors, target);
            }
        });
    }

    /// Arms the one-shot timer for the end of the next `starting` state, or cancels it.
    fn arm_timer(&self, tracker: &Tracker) {
        let hwnd = Some(HWND(self.app_hwnd as *mut _));
        match tracker.next_timeout_ms() {
            // SAFETY: our own window and timer id; setting the same id again restarts it.
            Some(ms) => unsafe {
                SetTimer(hwnd, wm::TIMER_STARTING, ms, None);
            },
            // SAFETY: as above.
            None => unsafe {
                let _ = KillTimer(hwnd, wm::TIMER_STARTING);
            },
        }
    }

    /// Runs one step of the tracker (`f`), takes the apps when the dock's view changed (once, for all docks), re-arms
    /// the timer.
    fn tracker_step(
        &mut self,
        bars: &mut [BarWindow],
        tracker: &mut Option<Tracker>,
        f: impl FnOnce(&mut Tracker) -> Delta,
    ) -> Delta {
        let Some(t) = tracker.as_mut() else {
            return Delta::default();
        };
        let delta = f(t);
        crate::trace::step("tracker rest");
        if delta.dock {
            self.shared.apps = t.model().apps();
            crate::trace::step("model apps");
            self.shared.rebuild();
            crate::trace::step("dock items");
            self.sync_views(bars);
        }
        self.arm_timer(t);
        crate::trace::step("timer");
        delta
    }
}

impl View {
    /// The view of `bar`, a new bar window: nothing of any old content is in it.
    fn new(app_hwnd: isize, clock: Clock, animations: bool, bar: &BarWindow) -> Self {
        Self::blank(
            app_hwnd,
            clock,
            animations,
            bar.hwnd(),
            bar.hwnds()[1] as u32,
        )
    }

    /// [`View::new`] from the handles of the bar (a view that is not in a window is what the tests use).
    fn blank(app_hwnd: isize, clock: Clock, animations: bool, bar: isize, input_hwnd: u32) -> Self {
        let mut animator = Animator::new(clock);
        if !animations || animator.clock().0.is_none() {
            animator.set_enabled(false);
        }
        Self {
            app_hwnd,
            animator,
            settings: Dock::default(),
            slots: Vec::new(),
            kinds: Vec::new(),
            geom: None,
            dpi: 96,
            strip: None,
            bar,
            input_hwnd,
            state: input::State::default(),
            cursor_dx: 0.0,
            frame: Frame::default(),
            poses: Vec::new(),
            target_a: Vec::new(),
            scratch: Vec::new(),
            has_image: Vec::new(),
            images_stale: true,
            icon_px: 0,
            drawn: 0,
            bouncing: HashSet::new(),
            label: None,
            hover_bounds: None,
            effects: Vec::new(),
            drag: None,
            monitor: Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            slide_f: 0.0,
            slide: None,
            slide_changed: false,
            dev_label: None,
            ah: None,
            hide_f: 0.0,
            trigger: None,
            trigger_over: false,
            menu_held: false,
            leave_at: None,
            fullscreen: false,
        }
    }

    // --- layout --------------------------------------------------------------------------------------------------

    /// Reserves the strip, sizes and places the window for the current items and settings, and draws. Replaces
    /// `placement::layout`; called on every relayout (settings, monitor, explorer). The settings and items are the
    /// shared ones (`DockUi::prepare`).
    ///
    /// Everything is laid out at the monitor's DPI times `dock.scale` (`bar::ui_dpi`).
    fn layout(&mut self, sh: &mut Shared, bar: &mut BarWindow, monitor: &MonitorDesc) -> Placed {
        // A new label look: the shown label has the old size, so it goes and the next hover draws it again.
        if label_changed(&self.settings, &sh.settings) {
            self.label = None;
            render::clear_label(bar.glass());
        }
        if self.settings != sh.settings {
            self.settings = sh.settings.clone();
        }
        // A slide goes on only in `follow` and while the layout is for the monitor it expects: another mode or
        // monitor (settings, unplugged) ends it where the dock stands.
        let cut = self.slide.as_ref().and_then(|s| {
            slide_end(
                sh.settings.monitor,
                s.phase,
                &s.from,
                &s.to.device,
                SlideCheck::Layout(&monitor.device),
            )
            .map(|why| (why, s.to.device.clone()))
        });
        if let Some((why, to)) = cut {
            self.cut_slide(sh, &to, why);
        }
        self.monitor = monitor.rect;
        self.dpi = crate::bar::ui_dpi(monitor.dpi, self.settings.scale);
        self.sync_items(sh);
        self.update_geometry(monitor.rect.width());
        self.compute_frame();
        let Some(g) = self.geom else {
            return Placed::NotRegistered;
        };
        // The mode first: a dock that is hidden is placed below the edge from its first frame.
        self.sync_autohide(&sh.front);
        let (placed, strip) = placement::layout_with(
            bar,
            monitor,
            &self.settings,
            self.dpi,
            &g.metrics,
            self.glass_piece(),
            self.offset(),
        );
        self.strip = strip;
        if strip.is_some() {
            self.after_place(sh, bar);
            self.sync_trigger();
            // A drag the new items ended no longer holds the dock.
            self.sync_hold(bar);
            // The glass is somewhere else (another monitor, another size): what covers it may be another window.
            self.sync_cover(bar, &sh.front);
        }
        placed
    }

    // --- autohide (`dock.space = autohide`, docs/shell-design.md 4) -----------------------------------------------

    /// How far down the dock is: the slide between monitors or the hiding, whichever is further.
    fn offset(&self) -> f32 {
        self.slide_f.max(self.hide_f)
    }

    /// The dock is hidden below the edge: it takes no input.
    fn is_hidden(&self) -> bool {
        self.ah.is_some_and(|m| m.is_hidden())
    }

    /// The glass at rest (not slid, not magnified) in screen pixels; `None` before the dock is placed.
    fn rest_glass(&self) -> Option<Rect> {
        let (strip, g) = (self.strip?, self.geom?);
        let (w, p) = (
            window_rect(strip, &g.metrics),
            super::piece(&g.metrics).rect,
        );
        Some(Rect {
            left: w.left + p.left,
            top: w.top + p.top,
            right: w.left + p.right,
            bottom: w.top + p.bottom,
        })
    }

    /// Does the front window of this dock's monitor, as `front` says, cover it? `None` when the reading says nothing or
    /// the dock is not placed.
    fn covered_by(&self, front: &dodge::Fronts) -> Option<bool> {
        self.rest_glass()
            .and_then(|glass| dodge::judge(front, glass, self.monitor))
    }

    /// The fronts are `front` (or this dock's glass is somewhere else): tells the rule whether its monitor's front window
    /// covers it.
    fn sync_cover(&mut self, bar: &mut BarWindow, front: &dodge::Fronts) {
        if let Some(out) = self.cover_out(front) {
            self.apply_out(bar, out);
        }
    }

    /// The rule's answer to `front`: `None` when the dock is not in the mode, is not placed or the reading says nothing.
    fn cover_out(&mut self, front: &dodge::Fronts) -> Option<autohide::Out> {
        let cover = self.covered_by(front)?;
        self.ah.as_mut().map(|m| m.cover(cover))
    }

    /// The rule of a dock switched into the mode: new (no window placed yet) it starts hidden; one on the screen is shown
    /// and hides when `front` covers it and the cursor is not on it. Nothing known of the foreground window or of the
    /// glass counts as covered (the dock hides; it comes back at the first reading that says otherwise).
    fn new_machine(&self, front: &dodge::Fronts) -> (Machine, bool) {
        let fresh = self.strip.is_none();
        let cover = self.covered_by(front).unwrap_or(true);
        let m = if fresh {
            Machine::new(true)
        } else {
            Machine::with(
                false,
                self.state.inside,
                self.drag.is_some() || self.menu_held,
                cover,
            )
        };
        (m, fresh)
    }

    /// Brings the rule in line with `dock.space`: a dock new in the mode starts hidden (it comes up when nothing covers
    /// it, see [`View::sync_cover`]); one that was on the screen hides when the foreground window covers it and the
    /// cursor is not on it (after the leave time); leaving the mode brings it back.
    fn sync_autohide(&mut self, front: &dodge::Fronts) {
        match (autohide::enabled(self.settings.space), self.ah.is_some()) {
            (true, false) => {
                // Without the trigger there would be no way to bring the dock back: no autohide then.
                let trigger = match Trigger::new() {
                    Ok(t) => t,
                    Err(e) => {
                        log::warn!("dock autohide: {e}; the dock stays where it is");
                        return;
                    }
                };
                // The inputs are set without stepping: the one `settle` decides on the timer (stepping them one by one
                // arms it at the first call and the answer is lost).
                let (mut m, fresh) = self.new_machine(front);
                let out = m.settle();
                log::info!(
                    "dock autohide: on ({})",
                    if fresh {
                        "starts hidden"
                    } else {
                        "hides after the cursor leaves"
                    }
                );
                self.ah = Some(m);
                self.trigger = Some(trigger);
                self.hide_f = if fresh {
                    autohide::HIDDEN
                } else {
                    autohide::SHOWN
                };
                self.slide_changed = true;
                self.leave_at = self.leave_after(out.timer);
            }
            (false, true) => {
                log::info!("dock autohide: off");
                self.ah = None;
                self.trigger = None;
                self.trigger_over = false;
                self.leave_at = None;
                self.animator.cancel(HIDE);
                self.hide_f = autohide::SHOWN;
                self.slide_changed = true;
            }
            _ => {}
        }
    }

    /// The leave time that follows a timer decision of the rule.
    fn leave_after(&self, timer: autohide::Timer) -> Option<Instant> {
        match timer {
            autohide::Timer::Arm => {
                Some(Instant::now() + Duration::from_millis(u64::from(autohide::LEAVE_MS)))
            }
            autohide::Timer::ArmReveal => {
                Some(Instant::now() + Duration::from_millis(u64::from(autohide::REVEAL_MS)))
            }
            autohide::Timer::Cancel => None,
            autohide::Timer::Keep => self.leave_at,
        }
    }

    /// The trigger window along the bottom edge of the monitor, or hidden (a fullscreen app runs there).
    ///
    /// As wide as the glass at rest. With another monitor under that span the bottom row is a pass-through edge: the
    /// reveal waits for a dwell there (`autohide::monitor_below`).
    fn sync_trigger(&mut self) {
        let (Some(strip), Some(g)) = (self.strip, self.geom) else {
            return;
        };
        let monitor = self.monitor;
        let fullscreen = self.fullscreen;
        let Some(t) = self.trigger.as_mut() else {
            return;
        };
        if fullscreen {
            t.hide();
        } else {
            let rect =
                autohide::trigger_rect(window_rect(strip, &g.metrics), g.metrics.glass_w, monitor);
            let others: Vec<Rect> = crate::monitors::enumerate()
                .into_iter()
                .map(|m| m.rect)
                .collect();
            t.set_dwell(autohide::monitor_below(rect, &others));
            t.place(rect);
        }
    }

    /// What the rule asked for: the leave timer and the slide.
    fn apply_out(&mut self, bar: &mut BarWindow, out: autohide::Out) {
        self.leave_at = self.leave_after(out.timer);
        if let Some(to) = out.slide {
            self.slide_changed = true;
            log::debug!(
                "dock autohide: {}",
                if to == autohide::SHOWN {
                    "reveals"
                } else {
                    "hides"
                }
            );
            if to == autohide::SHOWN {
                // What changed while it was hidden (items, look, size) is drawn once, before it comes up.
                self.render(bar.glass());
            }
            // The input region is the glass again while it comes up.
            self.update_input(bar);
            if !self.animator.start(HIDE, Anim::slide(self.hide_f, to)) {
                // Animations off: it is there at once.
                self.hide_f = to;
                self.finish_hide(bar);
            }
        }
    }

    /// The slide of the hiding ended (or there is nothing to animate): the window is where it goes, and the rule moves on.
    fn finish_hide(&mut self, bar: &mut BarWindow) {
        self.apply_slide(bar);
        self.slide_changed = true;
        let out = self.ah.as_mut().map(Machine::done);
        if let Some(out) = out {
            self.apply_out(bar, out);
        }
        // Hidden: no input. Shown: the glass.
        self.update_input(bar);
    }

    /// After a frame: the window follows the animated value; when the slide ended the rule is told.
    fn step_hide(&mut self, bar: &mut BarWindow) {
        let Some(phase) = self.ah.map(|m| m.phase()) else {
            return;
        };
        if let Some(v) = self.animator.value(HIDE) {
            self.hide_f = v;
        }
        if self.animator.is_running(HIDE) {
            self.apply_slide(bar);
        } else if matches!(phase, autohide::Phase::Revealing | autohide::Phase::Hiding) {
            self.finish_hide(bar);
        }
    }

    /// The screen point `cursor` is on the glass of this dock at rest (unknown: yes, nothing is changed).
    fn cursor_on_glass(&self, bar: &mut BarWindow, cursor: Option<(i32, i32)>) -> bool {
        let (Some((x, y)), Some(g)) = (cursor, self.geom) else {
            return true;
        };
        let (w, p) = (bar.glass().rect(), super::piece(&g.metrics).rect);
        (w.left + p.left..w.left + p.right).contains(&x)
            && (w.top + p.top..w.top + p.bottom).contains(&y)
    }

    /// The cursor is on the trigger or the dock, or it is not.
    fn sync_over(&mut self, bar: &mut BarWindow) {
        let over = self.trigger_over || self.state.inside;
        let out = self.ah.as_mut().map(|m| m.over(over));
        if let Some(out) = out {
            self.apply_out(bar, out);
        }
    }

    /// A drag of a pinned icon or one of the dock's menus holds the dock open.
    fn sync_hold(&mut self, bar: &mut BarWindow) {
        let held = self.drag.is_some() || self.menu_held;
        let out = self.ah.as_mut().map(|m| m.hold(held));
        if let Some(out) = out {
            self.apply_out(bar, out);
        }
    }

    /// The leave timer fired for the docks whose `leave_at` is not after `due`.
    fn leave_due(&mut self, bar: &mut BarWindow, due: Instant) {
        if !self.leave_at.is_some_and(|at| at <= due) {
            return;
        }
        self.leave_at = None;
        let out = self.ah.as_mut().map(Machine::timer);
        if let Some(out) = out {
            self.apply_out(bar, out);
        }
    }

    // --- the move to another monitor (W13) -----------------------------------------------------------------------

    /// The device the dock is moving to while it slides, `None` at rest.
    fn sliding_to(&self) -> Option<&str> {
        self.slide.as_ref().map(|s| s.to.device.as_str())
    }

    /// Moves the dock to monitor `to`: it slides down off its monitor, the reservation (one `QUERYPOS` + `SETPOS`,
    /// same registration) and the window go to `to` below its bottom edge, and it slides up. With animations off, or
    /// before the dock was placed, it jumps. Called again during a slide it turns toward the new monitor from where
    /// the window is.
    fn move_to(&mut self, sh: &mut Shared, bar: &mut BarWindow, to: &MonitorDesc) {
        // A hidden dock is not on the screen: nothing to slide, it is there when it is revealed.
        if self.strip.is_none() || !self.animator.is_enabled() || self.is_hidden() {
            self.end_slide();
            bar.device = to.device.clone();
            self.layout(sh, bar, to);
            return;
        }
        let from = match &self.slide {
            Some(s) if s.phase == SlidePhase::Out => s.from.clone(),
            Some(s) => s.to.device.clone(),
            None => bar.device.clone(),
        };
        if from == to.device && self.slide.is_none() {
            return;
        }
        log::debug!("dock slides from {from} to {}", to.device);
        self.slide = Some(Slide {
            phase: SlidePhase::Out,
            from,
            to: to.clone(),
        });
        self.slide_changed = true;
        if !self.animator.start(SLIDE, Anim::slide(self.slide_f, 1.0)) {
            self.step_slide(sh, bar, std::slice::from_ref(to));
        }
    }

    /// Ends the slide where it stands: the window goes back to rest on the next placement.
    fn end_slide(&mut self) {
        self.slide_changed |= self.slide.is_some();
        self.slide = None;
        self.slide_f = 0.0;
        self.animator.cancel(SLIDE);
    }

    /// Ends the slide to `to` before its time: logs the cause and tells the app that follow's home may be wrong.
    fn cut_slide(&mut self, sh: &mut Shared, to: &str, why: SlideEnd) {
        log::debug!("dock slide to {to} ends: {}", why.cause());
        sh.slide_cut = true;
        self.end_slide();
    }

    /// One step of the slide after a frame (or after a start that had nothing to animate): follows the animated value
    /// with the window, and changes the phase when one ended. `monitors` are the current ones: the target is read from
    /// them when the dock is below the old monitor's edge.
    fn step_slide(&mut self, sh: &mut Shared, bar: &mut BarWindow, monitors: &[MonitorDesc]) {
        while let Some((phase, to)) = self.slide.as_ref().map(|s| (s.phase, s.to.clone())) {
            if let Some(v) = self.animator.value(SLIDE) {
                self.slide_f = v;
            }
            if self.animator.is_running(SLIDE) {
                self.apply_slide(bar);
                return;
            }
            match phase {
                SlidePhase::Out => {
                    // The target as it is now: gone (unplugged) or no longer `follow` ends the slide here, the dock
                    // stays on its monitor.
                    let from = self
                        .slide
                        .as_ref()
                        .map(|s| s.from.clone())
                        .unwrap_or_default();
                    let now = slide_end(
                        sh.settings.monitor,
                        phase,
                        &from,
                        &to.device,
                        SlideCheck::Step(monitors),
                    );
                    let target = monitors.iter().find(|m| m.device == to.device).cloned();
                    let (Some(to), None) = (target, now) else {
                        self.cut_slide(sh, &to.device, now.unwrap_or(SlideEnd::TargetGone));
                        self.apply_slide(bar);
                        return;
                    };
                    // Below the old monitor's edge: the reservation and the window move, still out of sight.
                    if let Some(s) = self.slide.as_mut() {
                        s.phase = SlidePhase::In;
                    }
                    self.slide_f = 1.0;
                    bar.device = to.device.clone();
                    let t = std::time::Instant::now();
                    self.layout(sh, bar, &to);
                    log::debug!(
                        "dock slid out; reservation and window moved to {} in {} ms",
                        to.device,
                        t.elapsed().as_millis()
                    );
                    self.animator.start(SLIDE, Anim::slide(1.0, 0.0));
                }
                SlidePhase::In => {
                    log::debug!("dock slid in on {}", to.device);
                    self.end_slide();
                    self.apply_slide(bar);
                    return;
                }
            }
        }
    }

    /// The window at the current slide value, clipped to its monitor.
    fn apply_slide(&mut self, bar: &mut BarWindow) {
        let (Some(strip), Some(g)) = (self.strip, self.geom) else {
            return;
        };
        let at = placement::slid(
            window_rect(strip, &g.metrics),
            self.monitor.bottom,
            self.offset(),
        );
        bar.glass().set_clip(placement::clip(at, self.monitor));
        if let Err(e) = bar.glass().move_to(at) {
            log::warn!("dock slide: {e}");
        }
    }

    fn update_geometry(&mut self, monitor_w: i32) {
        let room = (monitor_w - 2 * scale(FILM, self.dpi)).max(1) as f32;
        let g = geometry(&self.settings, self.dpi, &self.kinds, room);
        if self.geom.as_ref() != Some(&g) {
            // Another size, another effect or another item count: the hover targets are stale.
            self.target_a.clear();
        }
        self.geom = Some(g);
    }

    /// The glass of the current frame as the piece the bar window places.
    fn glass_piece(&self) -> Piece {
        let (g, radius) = (self.frame.glass, self.geom.map_or(0, |g| g.metrics.radius));
        Piece {
            rect: Rect {
                left: g.x as i32,
                top: g.y as i32,
                right: (g.x + g.w) as i32,
                bottom: (g.y + g.h) as i32,
            },
            radius,
        }
    }

    /// The window changed (items, size): place it again in the same strip. No reservation work.
    fn replace(&mut self, sh: &mut Shared, bar: &mut BarWindow) {
        let Some(strip) = self.strip else { return };
        self.update_geometry(strip.width());
        self.compute_frame();
        let Some(g) = self.geom else { return };
        let at = placement::slid(
            window_rect(strip, &g.metrics),
            self.monitor.bottom,
            self.offset(),
        );
        bar.glass().set_clip(placement::clip(at, self.monitor));
        if let Err(e) = bar.place(at, &[self.glass_piece()]) {
            log::warn!("dock: {e}");
        }
        self.after_place(sh, bar);
        // The glass has another width: so has the trigger, and what covers it may be another window.
        self.sync_trigger();
        self.sync_cover(bar, &sh.front);
    }

    /// After the window is placed: its sprite bounds, icons, content, input region.
    fn after_place(&mut self, sh: &mut Shared, bar: &mut BarWindow) {
        let Some(g) = self.geom else { return };
        let m = g.metrics;
        let glass = bar.glass();
        glass.set_glass_bounds(
            0,
            Some(RectF {
                x: ((m.window_w - g.bound_w) / 2) as f32,
                y: m.head as f32,
                w: g.bound_w as f32,
                h: m.glass_h as f32,
            }),
        );
        self.refresh_content(sh, bar);
    }

    /// Icons, hover aims, the frame and the input region for the current items.
    fn refresh_content(&mut self, sh: &mut Shared, bar: &mut BarWindow) {
        self.ensure_images(sh, bar.glass());
        crate::trace::step("dock icons");
        self.retarget();
        if let (Some(i), None) = (self.dev_label, &self.label) {
            // `--show-label` counts the icons without the Start tile, so the same number names the same app with the button on or off.
            let start_tile = usize::from(
                self.slots
                    .first()
                    .and_then(Slot::item)
                    .is_some_and(|it| it.start),
            );
            self.set_hover(bar.glass(), Some(i + start_tile));
        }
        crate::trace::step("dock layout");
        self.render(bar.glass());
        crate::trace::step("dock render");
        self.update_input(bar);
        crate::trace::step("dock input");
    }

    // --- items ---------------------------------------------------------------------------------------------------

    /// Takes the shared items (`Shared::rebuild`, built once for all docks). `true` when they differ from this dock's.
    fn sync_items(&mut self, sh: &Shared) -> bool {
        // After a drop on another dock the pins of this one's settings are the old order.
        if self.settings.pinned != sh.settings.pinned {
            self.settings.pinned = sh.settings.pinned.clone();
        }
        if sh.slots == self.slots {
            return false;
        }
        let new = sh.slots.clone();
        let keys = |s: &[Slot]| {
            s.iter()
                .map(|s| s.item().map(|i| i.key.clone()))
                .collect::<Vec<_>>()
        };
        if log::log_enabled!(log::Level::Debug) {
            let line = new
                .iter()
                .map(|s| match s.item() {
                    Some(i) => format!(
                        "{}{}{}",
                        i.key,
                        if i.pinned { " [pin]" } else { "" },
                        if i.running() { " [run]" } else { "" }
                    ),
                    None => "|".to_string(),
                })
                .collect::<Vec<_>>()
                .join(", ");
            log::debug!("dock items: {line}");
        }
        let reordered = keys(&new) != keys(&self.slots);
        let keep: HashSet<u64> = new.iter().filter_map(Slot::item).map(Item::hash).collect();
        for gone in self
            .slots
            .iter()
            .filter_map(Slot::item)
            .filter(|i| !keep.contains(&i.hash()))
        {
            for kind in [SCALE, PRESS, BOUNCE, SHIFT] {
                self.animator.cancel(anim_id(gone.hash(), kind));
            }
            self.bouncing.remove(&gone.hash());
        }
        self.kinds = new.iter().map(Slot::kind).collect();
        let lead_changed = items::lead(&self.slots) != items::lead(&new);
        self.slots = new;
        // A drag goes on while the pinned icons are the ones it began with, at the same slots (a running app may come
        // and go after the divider); any other change, the Start button included, ends it where it stands.
        if self
            .drag
            .as_ref()
            .is_some_and(|d| lead_changed || d.keys != self.pinned_keys())
        {
            self.state.cancel_drag();
            self.end_drag(false);
        }
        if reordered {
            // Indices point at other icons now.
            self.state.items_changed();
            self.images_stale = true;
            self.label = None;
            self.target_a.clear();
        }
        self.sync_bounce();
        true
    }

    /// Starts the bounce of icons that started launching and ends it for those that stopped.
    fn sync_bounce(&mut self) {
        for it in self.slots.iter().filter_map(Slot::item) {
            let h = it.hash();
            if it.starting() {
                if self.bouncing.insert(h) {
                    self.animator.start(anim_id(h, BOUNCE), Anim::bounce());
                }
            } else if self.bouncing.remove(&h) {
                self.animator.cancel(anim_id(h, BOUNCE));
            }
        }
    }

    /// The apps (or the pins) changed: take the shared items and, when the window's size changed, place it again.
    fn apps_changed(&mut self, sh: &mut Shared, bar: &mut BarWindow) {
        let changed = self.sync_items(sh);
        crate::trace::step("dock sync items");
        if !changed {
            return;
        }
        // A drag the new items ended no longer holds the dock.
        self.sync_hold(bar);
        let Some(strip) = self.strip else { return };
        // The item count decides the width: a new window size is a new placement; anything else (foreground,
        // attention, a window more) only redraws.
        let before = self.geom.map(|g| g.metrics);
        self.update_geometry(strip.width());
        if self.geom.map(|g| g.metrics) == before {
            self.refresh_content(sh, bar);
        } else {
            self.replace(sh, bar);
            crate::trace::step("dock place");
        }
    }

    // --- icons ---------------------------------------------------------------------------------------------------

    /// Sets the icons the glass lacks from the shared cache. The cache keeps the sizes of all docks (`DockUi::retain_icons`).
    fn ensure_images(&mut self, sh: &mut Shared, glass: &mut GlassWindow) {
        let Some(g) = self.geom else { return };
        let px = icon_request_px(&g);
        if px != self.icon_px {
            self.icon_px = px;
            self.images_stale = true;
        }
        if self.images_stale {
            for i in 0..self.has_image.len().max(self.slots.len()) {
                glass.clear_image(i);
            }
            self.has_image.clear();
            self.images_stale = false;
        }
        self.has_image.resize(self.slots.len(), false);
        for (i, slot) in self.slots.iter().enumerate() {
            let (Slot::Item(item), false) = (slot, self.has_image[i]) else {
                continue;
            };
            if item.start {
                // Our own glyph, not an icon of the cache; it is rasterised at the size that fills its tile.
                let side = render::start_glyph_px(px);
                if let Some(img) = glyph::rasterize(Glyph::Windows, side) {
                    match glass.set_image(i, &img.rgba, img.size[0], img.size[1], Alpha::Straight) {
                        Ok(()) => self.has_image[i] = true,
                        Err(e) => log::warn!("dock start glyph: {e}"),
                    }
                }
                continue;
            }
            let Some(target) = &item.target else { continue };
            if let Some(img) = sh.icons.get(target, px) {
                match glass.set_image(i, &img.rgba, img.w, img.h, Alpha::Premultiplied) {
                    Ok(()) => self.has_image[i] = true,
                    Err(e) => log::warn!("dock icon {}: {e}", item.name),
                }
            }
        }
    }

    /// The icon worker delivered (the cache was pumped once for all docks).
    fn on_icons(&mut self, sh: &mut Shared, bar: &mut BarWindow) {
        self.ensure_images(sh, bar.glass());
        if !self.animator.is_animating() {
            self.render(bar.glass());
        }
    }

    // --- frame ---------------------------------------------------------------------------------------------------

    /// The frame for the animated values now.
    fn compute_frame(&mut self) {
        let Some(g) = self.geom else { return };
        let lead = items::lead(&self.slots);
        self.poses.clear();
        for (i, slot) in self.slots.iter().enumerate() {
            self.poses.push(match slot {
                Slot::Divider => Pose::REST,
                Slot::Item(it) => {
                    let h = it.hash();
                    let value = |kind, rest| self.animator.value(anim_id(h, kind)).unwrap_or(rest);
                    let mut pose = magnify::pose(g.effect, value(SCALE, 1.0), g.params.lift);
                    pose.visual *= value(PRESS, 1.0);
                    pose.lift += value(BOUNCE, 0.0) * g.params.bounce();
                    pose.dx = value(SHIFT, 0.0);
                    if let Some(d) = self.drag.as_ref().filter(|d| d.item + lead == i) {
                        pose.dx = d.dx;
                        pose.lift += reorder::lift(self.dpi);
                    }
                    pose
                }
            });
        }
        layout::frame_into(
            &mut self.frame,
            &g.params,
            &self.kinds,
            &self.poses,
            g.metrics.window_w as f32 / 2.0,
            g.metrics.head as f32,
        );
    }

    /// Computes the frame, sets the model of `glass` and draws it (one present when something changed).
    ///
    /// A hidden dock (`dock.space = autohide`) is not on the screen: nothing is drawn; the reveal draws once
    /// ([`View::apply_out`]).
    fn render(&mut self, glass: &mut GlassWindow) {
        if self.is_hidden() {
            return;
        }
        self.compute_frame();
        let Some(g) = self.geom else { return };
        let scheme = glass.look().scheme;
        render::draw(
            glass,
            &Drawing {
                frame: &self.frame,
                slots: &self.slots,
                params: &g.params,
                radius: g.metrics.radius as f32,
                has_image: &self.has_image,
                scheme,
                previous: self.drawn,
                raised: self
                    .drag
                    .as_ref()
                    .map(|d| d.item + items::lead(&self.slots)),
            },
        );
        self.drawn = self.slots.len();
        if let Some(l) = &self.label {
            if let (Some(rect), Some(Slot::Item(item))) =
                (self.frame.rects.get(l.slot), self.slots.get(l.slot))
            {
                let look = render::label_look(&self.settings, self.dpi);
                let origin = render::label_origin(
                    *rect,
                    l.size,
                    &look,
                    g.metrics.window_w as f32,
                    g.metrics.margin as f32,
                );
                render::set_label(glass, &item.name, &look, origin, l.size, scheme);
            }
        }
        glass.draw();
    }

    /// One frame of the clock at `target` (the clock was acknowledged by `DockUi`): advance the animations and draw.
    fn on_frame(
        &mut self,
        sh: &mut Shared,
        bar: &mut BarWindow,
        monitors: &[MonitorDesc],
        target: i64,
    ) {
        let running = self.animator.on_frame(target);
        self.step_slide(sh, bar, monitors);
        self.step_hide(bar);
        // A refraction frame that arrives while the dock animates rides on this tick's present (and the next ones).
        bar.glass().set_animating(running || self.slide.is_some());
        self.render(bar.glass());
        if !running && !self.state.inside {
            // Everything is at rest: forget the values (they equal the defaults).
            for it in self.slots.iter().filter_map(Slot::item) {
                self.animator.cancel(anim_id(it.hash(), SCALE));
                self.animator.cancel(anim_id(it.hash(), PRESS));
                if self.drag.is_none() {
                    self.animator.cancel(anim_id(it.hash(), SHIFT));
                }
            }
        }
    }

    /// `UISettings.AnimationsEnabled`. Off: running animations end where they were going.
    fn set_animations(
        &mut self,
        sh: &mut Shared,
        bar: &mut BarWindow,
        monitors: &[MonitorDesc],
        on: bool,
    ) {
        if self.animator.set_enabled(on) {
            // A running slide is finished: its phases run through now (no frame will come for them).
            if self.slide.is_some() {
                self.step_slide(sh, bar, monitors);
            }
            self.step_hide(bar);
            self.render(bar.glass());
        }
    }

    // --- hover, input region -------------------------------------------------------------------------------------

    /// Sets the aim of every icon from the cursor and the effect, and the region that takes input.
    fn retarget(&mut self) {
        let Some(g) = self.geom else { return };
        let n = self.slots.len();
        self.target_a.clear();
        self.target_a.resize(n, 1.0);
        // Magnification pauses during a drag: every icon settles to its rest size.
        if self.state.inside && self.drag.is_none() {
            match g.effect {
                HoverEffect::Magnify => {
                    let mg = Magnify::new(g.scale, g.params.icon + g.params.gap);
                    magnify::target_scales(
                        &g.params,
                        &self.kinds,
                        &mg,
                        self.cursor_dx,
                        &mut self.scratch,
                    );
                    self.target_a.copy_from_slice(&self.scratch);
                }
                effect => {
                    for i in 0..n {
                        self.target_a[i] =
                            magnify::target(effect, self.state.hover == Some(i), 1.0);
                    }
                }
            }
        }
        if g.effect != HoverEffect::None {
            for (slot, a) in self.slots.iter().zip(&self.target_a) {
                if let Slot::Item(it) = slot {
                    let id = anim_id(it.hash(), SCALE);
                    // Nothing hovered and nothing to settle: no value to keep.
                    if self.state.inside || self.animator.value(id).is_some() {
                        self.animator.start(id, Anim::follow(*a));
                    }
                }
            }
        }
        self.hover_bounds = self.state.inside.then(|| self.target_bounds(&g));
    }

    /// The input rectangle for the aimed state: the glass and every icon where they are headed.
    fn target_bounds(&self, g: &Geometry) -> (i32, i32, i32, i32) {
        let lead = items::lead(&self.slots);
        let poses: Vec<Pose> = self
            .slots
            .iter()
            .zip(&self.target_a)
            .enumerate()
            .map(|(i, (s, a))| match s {
                Slot::Item(_) => {
                    let mut pose = magnify::pose(g.effect, *a, g.params.lift);
                    // The dragged icon is lifted and slides: the input region has to hold it.
                    if let Some(d) = self.drag.as_ref().filter(|d| d.item + lead == i) {
                        pose.dx = d.dx;
                        pose.lift += reorder::lift(self.dpi);
                        pose.visual *= reorder::DRAG_SCALE;
                    }
                    pose
                }
                Slot::Divider => Pose::REST,
            })
            .collect();
        let mut f = Frame::default();
        layout::frame_into(
            &mut f,
            &g.params,
            &self.kinds,
            &poses,
            g.metrics.window_w as f32 / 2.0,
            g.metrics.head as f32,
        );
        layout::hover_bounds(&f)
    }

    /// The glass at rest while the cursor is elsewhere; the glass and the raised icons while it is on the dock.
    fn update_input(&mut self, bar: &mut BarWindow) {
        let Some(g) = self.geom else { return };
        let spans = match self.hover_bounds {
            _ if self.is_hidden() => Vec::new(),
            Some(b) => vec![b],
            None => crate::bar::input_spans(&[super::piece(&g.metrics)]),
        };
        if let Err(e) = bar.glass().set_input(&spans) {
            log::warn!("dock input region: {e}");
        }
    }

    // --- mouse ---------------------------------------------------------------------------------------------------

    fn on_mouse(&mut self, sh: &mut Shared, bar: &mut BarWindow, m: input::Mouse) {
        let Some(g) = self.geom else { return };
        if m.kind != input::Kind::Leave {
            self.cursor_dx = m.x - g.metrics.window_w as f32 / 2.0;
        }
        let under = input::hit(&self.frame, &self.kinds, m.x);
        let mut effects = std::mem::take(&mut self.effects);
        effects.clear();
        // With fewer than two pinned icons there is nothing to reorder: a press stays a click.
        let pinned = self.pinned_count();
        let rule = input::DragRule {
            threshold: reorder::threshold(self.dpi),
            first: items::lead(&self.slots),
            pinned: if pinned >= 2 { pinned } else { 0 },
        };
        self.state.apply_with(m, under, rule, &mut effects);
        for e in effects.drain(..) {
            self.effect(sh, bar, e, m);
        }
        self.effects = effects;
        self.retarget();
        self.update_input(bar);
        if !self.animator.is_animating() {
            self.render(bar.glass());
        }
        // The cursor is on the dock or it left; a drag began or ended.
        self.sync_over(bar);
        self.sync_hold(bar);
    }

    fn effect(&mut self, sh: &mut Shared, bar: &mut BarWindow, e: input::Effect, m: input::Mouse) {
        use input::Effect;
        match e {
            Effect::Enter => {}
            Effect::Leave => {}
            Effect::Hover(i) => self.set_hover(bar.glass(), i),
            Effect::Press { item, down } => {
                if let Some(it) = self.slots.get(item).and_then(Slot::item) {
                    self.animator
                        .start(anim_id(it.hash(), PRESS), Anim::press(down));
                }
            }
            Effect::Click(i) => self.click(i),
            Effect::Context(i) => self.context(bar, i, m),
            Effect::DragStart(i) => self.drag_start(i),
            Effect::DragMove => self.drag_move(m.x),
            Effect::DragEnd { drop, .. } => {
                // A new order is saved: the items change for every dock (the others follow in `DockUi`).
                if let Some(pins) = self.end_drag(drop) {
                    sh.set_pins(pins);
                    self.sync_items(sh);
                    self.ensure_images(sh, bar.glass());
                }
            }
        }
    }

    // --- reordering ----------------------------------------------------------------------------------------------

    /// The slots before the divider that are pinned items (the Start button in front of them is not one).
    fn pinned_count(&self) -> usize {
        self.slots
            .iter()
            .skip(items::lead(&self.slots))
            .take_while(|s| s.item().is_some_and(|i| i.pinned))
            .count()
    }

    fn pinned_keys(&self) -> Vec<String> {
        self.slots
            .iter()
            .skip(items::lead(&self.slots))
            .map_while(|s| s.item().filter(|i| i.pinned))
            .map(|i| i.key.clone())
            .collect()
    }

    /// The pinned icons at rest in window pixels.
    fn strip(&self) -> Option<Strip> {
        let g = self.geom?;
        let rest = layout::rest(&g.params, &self.kinds);
        let origin = g.metrics.window_w as f32 / 2.0 - rest.total / 2.0;
        Some(Strip {
            first_left: origin
                + rest
                    .left
                    .get(items::lead(&self.slots))
                    .copied()
                    .unwrap_or(0.0),
            pitch: g.params.icon + g.params.gap,
            icon: g.params.icon,
            count: self.pinned_count(),
        })
    }

    /// The press on slot `slot` (a pinned icon) became a drag: the icon lifts, the others stay put until it moves. The
    /// drag counts pinned icons only: its `item` is the place among them, the Start button in front not counted.
    fn drag_start(&mut self, slot: usize) {
        let Some(item) = slot.checked_sub(items::lead(&self.slots)) else {
            return;
        };
        let keys = self.pinned_keys();
        let Some(key) = keys.get(item) else { return };
        // The pins of the settings must give these very items, or the drop could not write them back.
        let saved: Vec<String> = items::pin_slots(&self.settings.pinned)
            .into_iter()
            .map(|(_, k)| k)
            .collect();
        if saved != keys {
            self.state.cancel_drag();
            return;
        }
        self.animator.start(
            anim_id(items::key_hash(key), PRESS),
            Anim::tween_to(reorder::DRAG_SCALE, PRESS_DURATION, Curve::EaseOut),
        );
        self.drag = Some(Drag {
            item,
            to: item,
            dx: 0.0,
            targets: vec![0.0; keys.len()],
            keys,
        });
        self.arm_escape(true);
    }

    /// The cursor moved to window x `x` during a drag: the icon follows it, and the others make room for the place it
    /// would drop at.
    fn drag_move(&mut self, x: f32) {
        let Some(strip) = self.strip() else { return };
        let press_x = self.state.press_x();
        let Some(d) = self.drag.as_mut() else { return };
        d.dx = strip.dragged_dx(d.item, press_x, x);
        let to = strip.drop_index(d.item, d.dx);
        if to == d.to {
            return;
        }
        d.to = to;
        let mut targets = Vec::with_capacity(strip.count);
        strip.offsets(d.item, to, &mut targets);
        let (item, old) = (d.item, std::mem::replace(&mut d.targets, targets.clone()));
        let keys = d.keys.clone();
        for (j, (key, target)) in keys.iter().zip(&targets).enumerate() {
            if j == item || old.get(j) == Some(target) {
                continue;
            }
            let id = anim_id(items::key_hash(key), SHIFT);
            let from = self.animator.value(id).unwrap_or(0.0);
            self.animator.start(
                id,
                Anim::Tween {
                    from: Some(from),
                    to: *target,
                    duration: REORDER_DURATION,
                    curve: Curve::EaseOut,
                },
            );
        }
    }

    /// Ends the drag. With `drop` and a new place the order is written to `dock.pinned` (once, whatever the number of
    /// docks) and returned: the caller rebuilds the items in it. Every pinned icon then slides from where it is to its
    /// place (the new order's), and the dragged one settles. Without (Esc, the cursor left, the pins changed)
    /// everything slides back.
    fn end_drag(&mut self, drop: bool) -> Option<Vec<Pin>> {
        let d = self.drag.take()?;
        self.arm_escape(false);
        let moved = if drop && d.to != d.item {
            self.strip()
        } else {
            None
        };
        let new_pins = moved.and_then(|_| self.save_order(&d));
        let (offsets, shift) = match (moved, &new_pins) {
            (Some(s), Some(_)) => {
                let mut v = Vec::new();
                s.offsets(d.item, d.to, &mut v);
                (v, s.settled_shift(d.item, d.to))
            }
            _ => (Vec::new(), 0.0),
        };
        for (j, key) in d.keys.iter().enumerate() {
            let id = anim_id(items::key_hash(key), SHIFT);
            // Where the icon is now, relative to the place the new order gives it.
            let (now, delta) = if j == d.item {
                (d.dx, shift)
            } else {
                (
                    self.animator.value(id).unwrap_or(0.0),
                    offsets.get(j).copied().unwrap_or(0.0),
                )
            };
            self.animator.start(
                id,
                Anim::Tween {
                    from: Some(now - delta),
                    to: 0.0,
                    duration: REORDER_DURATION,
                    curve: Curve::EaseOut,
                },
            );
        }
        if let Some(key) = d.keys.get(d.item) {
            self.animator
                .start(anim_id(items::key_hash(key), PRESS), Anim::press(false));
        }
        new_pins
    }

    /// Writes the dropped order to `settings.json`; the pins as saved, or `None` when nothing was written.
    fn save_order(&self, d: &Drag) -> Option<Vec<dbb_config::Pin>> {
        let path = dbb_config::settings_path()?;
        match reorder_app(&path, &d.keys, d.item, d.to) {
            Ok(Some(pins)) => Some(pins),
            Ok(None) => {
                log::info!("dock: the pins changed during the drag; the order stays as it is");
                None
            }
            Err(e) => {
                log::warn!("dock: cannot save the new order of the pins: {e}");
                None
            }
        }
    }

    /// Esc (the hot key that exists during a drag) or any other cancel from outside: the icon slides back.
    fn cancel_drag(&mut self, bar: &mut BarWindow) {
        if self.state.cancel_drag().is_none() {
            return;
        }
        self.end_drag(false);
        self.retarget();
        self.update_input(bar);
        if !self.animator.is_animating() {
            self.render(bar.glass());
        }
        self.sync_hold(bar);
    }

    /// Registers (or frees) Esc as a global hot key: a drag with the mouse never has the keyboard focus (the dock does
    /// not take it), so this is how Esc reaches us. It exists only while an icon is dragged.
    fn arm_escape(&self, on: bool) {
        let hwnd = Some(HWND(self.app_hwnd as *mut _));
        // SAFETY: plain calls with our own window and a fixed id; a failed registration (another program holds Esc)
        // only means Esc does not cancel, and freeing a hot key that is not registered is an error value.
        unsafe {
            if on {
                if let Err(e) =
                    RegisterHotKey(hwnd, wm::HOTKEY_ESC, MOD_NOREPEAT, u32::from(VK_ESCAPE.0))
                {
                    log::debug!("dock: Esc hot key: {e}");
                }
            } else {
                let _ = UnregisterHotKey(hwnd, wm::HOTKEY_ESC);
            }
        }
    }

    /// The label follows the hovered icon; its text is rasterised here, not in the frame tick.
    fn set_hover(&mut self, glass: &mut GlassWindow, hovered: Option<usize>) {
        self.label = None;
        render::clear_label(glass);
        // No label while Start is open: it would be drawn behind it (docs/shell-design.md 6.4). `--show-label` is a dev aid and follows too.
        if !start_gate::label_allowed(self.settings.label, start_gate::start_open()) {
            return;
        }
        let Some(i) = hovered else { return };
        let Some(Slot::Item(item)) = self.slots.get(i) else {
            return;
        };
        let look = render::label_look(&self.settings, self.dpi);
        let Some(size) = render::label_size(&item.name, look.style) else {
            return;
        };
        self.label = Some(Label { slot: i, size });
        // Rasterise now; `render` only moves it.
        if let (Some(g), Some(rect)) = (self.geom, self.frame.rects.get(i)) {
            let origin = render::label_origin(
                *rect,
                size,
                &look,
                g.metrics.window_w as f32,
                g.metrics.margin as f32,
            );
            render::set_label(glass, &item.name, &look, origin, size, glass.look().scheme);
        }
        debug_assert_eq!(LABEL_SLOT, 0);
    }

    /// Left click: the rules of `apps::launch` (launch, activate, minimise all).
    fn click(&mut self, i: usize) {
        let Some(item) = self.slots.get(i).and_then(Slot::item) else {
            return;
        };
        if let Some(action) = item.start_action(false) {
            run_start(action, self.monitor);
            return;
        }
        let (windows, foreground, starting) = match &item.app {
            Some(a) => (
                a.windows
                    .iter()
                    .map(|w| AppWindow::probe(w.hwnd))
                    .collect::<Vec<_>>(),
                a.foreground,
                a.starting,
            ),
            None => (Vec::new(), false, false),
        };
        let action = launch::click_action(&windows, foreground, starting);
        let target = item.target.clone().unwrap_or_default();
        let id = target.app_id();
        log::debug!("dock click on {}: {action:?}", item.name);
        launch::run(
            &action,
            &target,
            launch_done(id, self.app_hwnd, target.app_ids()),
        );
    }

    /// Right click: a menu request for the icon, or for the empty dock. The menus are W14's.
    fn context(&mut self, bar: &mut BarWindow, i: Option<usize>, m: input::Mouse) {
        // The Start button has no menu of ours: the real taskbar's right click is the power user menu.
        if let Some(action) = i
            .and_then(|i| self.slots.get(i))
            .and_then(Slot::item)
            .and_then(|it| it.start_action(true))
        {
            run_start(action, self.monitor);
            return;
        }
        let window = bar.glass().rect();
        let at = |x: f32, y: f32| Anchor {
            x: window.left + x.round() as i32,
            y: window.top + y.round() as i32,
        };
        let request = match i.and_then(|i| {
            self.slots
                .get(i)
                .and_then(Slot::item)
                .zip(self.frame.rects.get(i))
        }) {
            Some((item, r)) => Request::Item {
                app: item.app.clone(),
                pinned: item.pinned,
                name: item.name.clone(),
                target: item.target.clone(),
                anchor: at(r.x + r.w / 2.0, r.y),
            },
            None => Request::Empty {
                anchor: at(m.x, m.y),
            },
        };
        // The menu holds an auto-hiding dock open until its popup closes (`wm::POPUP_CLOSED`).
        self.menu_held = true;
        menus::request(request, self.monitor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::AppId;
    use dbb_config::DockSpace;

    fn icons(n: usize) -> Vec<Kind> {
        vec![Kind::Icon; n]
    }

    fn monitor(device: &str, left: i32, dpi: u32) -> MonitorDesc {
        MonitorDesc {
            device: device.into(),
            handle: left as isize,
            rect: Rect {
                left,
                top: 0,
                right: left + 2560,
                bottom: 1440,
            },
            dpi,
            refresh_hz: 60,
            primary: left == 0,
        }
    }

    #[test]
    fn a_slide_goes_on_only_in_follow_and_to_a_monitor_that_is_still_there() {
        use SlideCheck::{Layout, Step};
        use SlidePhase::{In, Out};
        let two = [monitor("D1", 0, 96), monitor("D2", 2560, 96)];
        assert_eq!(
            slide_end(DockMonitor::Follow, Out, "D1", "D2", Step(&two)),
            None
        );
        // The mode changed mid-slide (follow -> all / primary): the slide ends, the docks stay one per device.
        for mode in [DockMonitor::All, DockMonitor::Primary] {
            assert_eq!(
                slide_end(mode, Out, "D1", "D2", Step(&two)),
                Some(SlideEnd::ModeChanged)
            );
            assert_eq!(
                slide_end(mode, In, "D1", "D2", Layout("D2")),
                Some(SlideEnd::ModeChanged)
            );
        }
        // The target was unplugged: no stale rectangle is registered.
        assert_eq!(
            slide_end(DockMonitor::Follow, Out, "D1", "D2", Step(&two[..1])),
            Some(SlideEnd::TargetGone)
        );
        // Mode first: both at once reports the mode.
        assert_eq!(
            slide_end(DockMonitor::All, Out, "D1", "D2", Step(&two[..1])),
            Some(SlideEnd::ModeChanged)
        );
        // Sliding in, the target was already taken: a missing monitor list entry no longer matters.
        assert_eq!(
            slide_end(DockMonitor::Follow, In, "D1", "D2", Step(&two[..1])),
            None
        );
    }

    #[test]
    fn a_layout_for_another_monitor_ends_the_slide() {
        use SlideCheck::Layout;
        use SlidePhase::{In, Out};
        // Out: the dock is still on the old monitor; In: it is on the new one.
        assert_eq!(
            slide_end(DockMonitor::Follow, Out, "D1", "D2", Layout("D1")),
            None
        );
        assert_eq!(
            slide_end(DockMonitor::Follow, Out, "D1", "D2", Layout("D2")),
            Some(SlideEnd::MonitorChanged)
        );
        assert_eq!(
            slide_end(DockMonitor::Follow, In, "D1", "D2", Layout("D2")),
            None
        );
        assert_eq!(
            slide_end(DockMonitor::Follow, In, "D1", "D2", Layout("D1")),
            Some(SlideEnd::MonitorChanged)
        );
        assert_ne!(SlideEnd::ModeChanged.cause(), SlideEnd::TargetGone.cause());
    }

    #[test]
    fn the_three_values_of_an_icon_have_distinct_ids_and_icons_do_not_collide() {
        let a = anim_id(0xABCD_EF12_3456_7890, SCALE);
        let b = anim_id(0xABCD_EF12_3456_7890, PRESS);
        let c = anim_id(0xABCD_EF12_3456_7890, BOUNCE);
        assert!(a != b && b != c && a != c);
        assert_ne!(anim_id(0x1000, SCALE), anim_id(0x1004, SCALE));
    }

    fn shared(pins: &[&str]) -> Shared {
        let pin = |p: &&str| Pin {
            path: Some((*p).into()),
            ..Pin::default()
        };
        let mut sh = Shared {
            icons: IconCache::new(Notify { hwnd: 0, msg: 0 }),
            settings: Dock {
                pinned: pins.iter().map(pin).collect(),
                ..Dock::default()
            },
            apps: Vec::new(),
            slots: Vec::new(),
            reordered: false,
            slide_cut: false,
            front: dodge::Fronts::default(),
        };
        sh.rebuild();
        sh
    }

    fn keys(sh: &Shared) -> Vec<String> {
        sh.slots
            .iter()
            .filter_map(Slot::item)
            .map(|i| i.key.clone())
            .collect()
    }

    #[test]
    fn the_items_are_built_once_and_the_drop_of_a_drag_reorders_them_for_every_dock() {
        let mut sh = shared(&["c:\\a.exe", "c:\\b.exe"]);
        let before = keys(&sh);
        assert_eq!(before.len(), 2);
        assert!(!sh.reordered);
        let pin = |p: &str| Pin {
            path: Some(p.into()),
            ..Pin::default()
        };
        sh.set_pins(vec![pin("c:\\b.exe"), pin("c:\\a.exe")]);
        assert!(sh.reordered, "the other docks are told");
        assert_eq!(keys(&sh), [before[1].clone(), before[0].clone()]);
        assert_eq!(
            sh.settings.pinned[0].path.as_deref(),
            Some("c:\\b.exe"),
            "the pins the docks copy are the new order"
        );
    }

    /// A view without a window that took the items `sh` has, for the pinned apps in `sh` (a fake glass).
    fn view_with_items(sh: &Shared) -> View {
        let mut v = View::blank(0, Clock(Rc::new(None)), false, 1, 2);
        v.settings = sh.settings.clone();
        v.geom = Some(geometry(&v.settings, 96, &icons(sh.slots.len()), 2542.0));
        assert!(v.sync_items(sh));
        v
    }

    #[test]
    fn the_start_button_is_the_first_slot_and_the_pinned_part_begins_after_it() {
        let mut off = shared(&["c:\\a.exe", "c:\\b.exe"]);
        let mut on = shared(&["c:\\a.exe", "c:\\b.exe"]);
        on.settings.start_button = true;
        on.rebuild();
        off.rebuild();
        let (v_off, v_on) = (view_with_items(&off), view_with_items(&on));
        assert_eq!(
            (v_off.slots.len(), v_on.slots.len()),
            (2, 3),
            "one item wider"
        );
        assert_eq!(v_on.kinds, icons(3));
        assert!(
            v_on.slots[0].item().unwrap().start
                && v_on.slots[1..].iter().all(|s| !s.item().unwrap().start)
        );
        // The pins are the ones of the settings: the Start button is not among them.
        assert_eq!((v_off.pinned_count(), v_on.pinned_count()), (2, 2));
        assert_eq!(v_on.pinned_keys(), v_off.pinned_keys());
        assert_eq!(v_on.settings.pinned, off.settings.pinned);
        // The strip the pinned icons reorder in starts at the first pinned icon: relative to the glass centre it is half
        // a pitch right of where it was (the dock is centred and one item wider).
        let (s_off, s_on) = (v_off.strip().unwrap(), v_on.strip().unwrap());
        assert_eq!((s_off.count, s_on.count), (2, 2));
        let from_centre =
            |v: &View, s: &Strip| s.first_left - v.geom.unwrap().metrics.window_w as f32 / 2.0;
        let shift = from_centre(&v_on, &s_on) - from_centre(&v_off, &s_off);
        assert!(
            (shift - s_on.pitch / 2.0).abs() < 0.01,
            "{shift} {}",
            s_on.pitch
        );
        // Pressing Start never begins a drag, and the press on a pinned icon is slot 1.
        let mut v = view_with_items(&on);
        v.drag_start(0);
        assert!(v.drag.is_none());
    }

    #[test]
    fn toggling_the_start_button_ends_a_drag_that_counts_slots() {
        let off = shared(&["c:\\a.exe", "c:\\b.exe"]);
        let mut on = shared(&["c:\\a.exe", "c:\\b.exe"]);
        on.settings.start_button = true;
        on.rebuild();
        let mut v = view_with_items(&off);
        let keys = v.pinned_keys();
        v.drag = Some(Drag {
            item: 1,
            to: 1,
            dx: 0.0,
            targets: vec![0.0; 2],
            keys,
        });
        assert!(v.sync_items(&on));
        assert!(v.drag.is_none(), "the same pinned apps, but at other slots");
    }

    // --- the cover rule on a view without a window (a fake glass) ------------------------------------------------

    /// A view that is placed in a strip at the bottom of a 2560x1440 monitor, with the dock in `autohide` mode.
    fn placed_view(strip_left: i32) -> View {
        let mut v = View::blank(0, Clock(Rc::new(None)), false, 1, 2);
        v.settings = Dock {
            space: DockSpace::Autohide,
            ..Dock::default()
        };
        v.geom = Some(geometry(&v.settings, 96, &icons(7), 2542.0));
        v.monitor = Rect {
            left: strip_left,
            top: 0,
            right: strip_left + 2560,
            bottom: 1440,
        };
        v.strip = Some(Rect {
            left: strip_left,
            top: 1340,
            right: strip_left + 2560,
            bottom: 1440,
        });
        v
    }

    fn arm() -> autohide::Out {
        autohide::Out {
            slide: None,
            timer: autohide::Timer::Arm,
        }
    }

    #[test]
    fn the_same_reading_twice_and_a_keep_reading_change_nothing() {
        let mut sh = shared(&[]);
        let w = dodge::Fronts::window(Rect {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1440,
        });
        assert!(sh.take_front(w.clone()), "the first real reading");
        assert!(!sh.take_front(w.clone()), "the same again");
        assert!(
            !sh.take_front(dodge::Fronts::of(dodge::Front::Keep)),
            "Keep says nothing"
        );
        assert_eq!(sh.front, w, "and does not replace what was read");
        assert!(sh.take_front(dodge::Fronts::of(dodge::Front::Clear)));
        assert!(!sh.take_front(dodge::Fronts::of(dodge::Front::Keep)));
        assert_eq!(
            sh.front,
            dodge::Fronts::of(dodge::Front::Clear),
            "a dock switched into the mode now starts from the last real reading"
        );
        // The same foreground with another front window on a monitor is a new reading: the docks judge again.
        let behind = dodge::Behind {
            monitor: Rect {
                left: 0,
                top: 0,
                right: 2560,
                bottom: 1440,
            },
            frame: Rect {
                left: 0,
                top: 0,
                right: 100,
                bottom: 100,
            },
        };
        assert!(sh.take_front(dodge::Fronts {
            behind: vec![behind],
            ..dodge::Fronts::of(dodge::Front::Clear)
        }));
        // A `Keep` foreground (a menu of ours has the focus) still brings the fronts of the monitors, and keeps the focus.
        let kept = dodge::Fronts {
            behind: vec![behind],
            ..dodge::Fronts::of(dodge::Front::Keep)
        };
        assert!(!sh.take_front(kept), "the same fronts");
        assert!(
            sh.take_front(dodge::Fronts::of(dodge::Front::Keep)),
            "a front window went away"
        );
        assert_eq!(sh.front, dodge::Fronts::of(dodge::Front::Clear));
        // Before the first real reading there is nothing to judge.
        let mut fresh = shared(&[]);
        assert!(!fresh.take_front(dodge::Fronts {
            behind: vec![behind],
            ..dodge::Fronts::of(dodge::Front::Keep)
        }));
    }

    #[test]
    fn a_foreground_window_that_was_closed_under_a_menu_stops_covering_the_dock() {
        let mut sh = shared(&[]);
        let frame = Rect {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1440,
        };
        let w = dodge::Fronts {
            window: 0x77,
            ..dodge::Fronts::window(frame)
        };
        assert!(sh.take_front_with(w.clone(), |_| true));
        // A menu of ours has the focus; the window is still there: nothing changes.
        assert!(!sh.take_front_with(dodge::Fronts::of(dodge::Front::Keep), |h| h == 0x77));
        assert_eq!(sh.front, w);
        // The window was closed (from a dock menu): the stored foreground is dropped and the docks judge again.
        assert!(sh.take_front_with(dodge::Fronts::of(dodge::Front::Keep), |_| false));
        assert_eq!(
            sh.front,
            dodge::Fronts::of(dodge::Front::Clear),
            "no cover, no place, no window to ask about again"
        );
        assert!(
            !sh.take_front_with(dodge::Fronts::of(dodge::Front::Keep), |_| false),
            "dropped once"
        );
        // A reading without a handle (a window that was never asked about) is never dropped.
        let mut other = shared(&[]);
        assert!(other.take_front_with(dodge::Fronts::window(frame), |_| false));
        assert!(!other.take_front_with(dodge::Fronts::of(dodge::Front::Keep), |_| false));
        assert_eq!(other.front, dodge::Fronts::window(frame));
    }

    #[test]
    fn a_dock_switched_into_the_mode_is_covered_until_the_foreground_says_otherwise() {
        let glass = |v: &View| v.rest_glass().unwrap();
        let v = placed_view(0);
        // Nothing read yet (Keep): covered, so it hides after the leave time (the first real reading corrects it).
        let (mut m, fresh) = v.new_machine(&dodge::Fronts::of(dodge::Front::Keep));
        assert!(!fresh);
        assert_eq!(m.settle(), arm());
        // A window over the glass: the same. A desktop or a window that misses the glass: it stays.
        let (mut m, _) = v.new_machine(&dodge::Fronts::window(glass(&v)));
        assert_eq!(m.settle(), arm());
        let (mut m, _) = v.new_machine(&dodge::Fronts::of(dodge::Front::Clear));
        assert_eq!(
            m.settle(),
            autohide::Out {
                slide: None,
                timer: autohide::Timer::Keep
            }
        );
        let g = glass(&v);
        let (mut m, _) = v.new_machine(&dodge::Fronts::window(Rect {
            left: 0,
            top: 0,
            right: 100,
            bottom: g.top,
        }));
        assert_eq!(m.settle().timer, autohide::Timer::Keep);
        // The focus on another monitor, this monitor's own app maximised there: covered all the same.
        let other = dodge::Fronts {
            behind: vec![dodge::Behind {
                monitor: v.monitor,
                frame: v.monitor,
            }],
            ..dodge::Fronts::window(Rect {
                left: -2560,
                top: 0,
                right: 0,
                bottom: 1440,
            })
        };
        let (mut m, _) = v.new_machine(&other);
        assert_eq!(m.settle(), arm());
        // A dock that is not placed yet starts hidden, whatever is in front.
        let mut unplaced = placed_view(0);
        unplaced.strip = None;
        let (m, fresh) = unplaced.new_machine(&dodge::Fronts::of(dodge::Front::Clear));
        assert!(fresh && m.is_hidden());
        // The cursor on the dock holds it open.
        let mut on = placed_view(0);
        on.state.inside = true;
        let (mut m, _) = on.new_machine(&dodge::Fronts::window(glass(&on)));
        assert_eq!(m.settle().timer, autohide::Timer::Keep);
    }

    #[test]
    fn the_cover_is_judged_again_after_the_glass_moved() {
        let mut v = placed_view(0);
        let front = dodge::Fronts::window(Rect {
            left: -2560,
            top: 0,
            right: 0,
            bottom: 1440,
        });
        // The dock is on the monitor at the origin: the window maximised on the monitor left of it misses the glass.
        let (m, _) = v.new_machine(&dodge::Fronts::of(dodge::Front::Clear));
        v.ah = Some(m);
        assert_eq!(
            v.cover_out(&front),
            Some(autohide::Out {
                slide: None,
                timer: autohide::Timer::Keep
            }),
            "still not covered: nothing to do"
        );
        assert!(v.ah.unwrap().is_settled_shown());
        // The dock moves to that monitor (a relayout puts the glass there): the same window now covers it.
        v.monitor = Rect {
            left: -2560,
            top: 0,
            right: 0,
            bottom: 1440,
        };
        v.strip = Some(Rect {
            left: -2560,
            top: 1340,
            right: 0,
            bottom: 1440,
        });
        assert_eq!(v.cover_out(&front), Some(arm()), "the leave time starts");
        // And back: it ends, the leave time is cancelled.
        v.monitor = Rect {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1440,
        };
        v.strip = Some(Rect {
            left: 0,
            top: 1340,
            right: 2560,
            bottom: 1440,
        });
        assert_eq!(
            v.cover_out(&front),
            Some(autohide::Out {
                slide: None,
                timer: autohide::Timer::Cancel
            })
        );
        // A dock that is not placed, or not in the mode, hears nothing.
        v.strip = None;
        assert_eq!(v.cover_out(&front), None);
        let mut off = placed_view(0);
        assert_eq!(off.cover_out(&front), None);
    }

    #[test]
    fn icons_are_asked_for_at_their_largest_drawn_size() {
        let d = Dock::default();
        let g = geometry(&d, 96, &icons(7), 2542.0);
        assert_eq!(icon_request_px(&g), 90); // 56 * 1.6 = 89.6
        let g = geometry(
            &Dock {
                hover_effect: HoverEffect::Grow,
                ..d.clone()
            },
            96,
            &icons(7),
            2542.0,
        );
        assert_eq!(icon_request_px(&g), 61); // 56 * 1.08 = 60.5
        let g = geometry(
            &Dock {
                hover_effect: HoverEffect::None,
                ..d
            },
            96,
            &icons(7),
            2542.0,
        );
        assert_eq!(icon_request_px(&g), 56);
    }

    #[test]
    fn launches_that_succeeded_are_handed_over_once() {
        let _ = take_launched();
        // No window to post to (0): the id is queued, the post is skipped by the failing call.
        // (No identities to cancel either: the registry of failed launches is shared with other tests.)
        launch_done(Some(AppId::from_path("c:\\a.exe").unwrap()), 0, Vec::new())(Ok(()));
        launch_done(Some(AppId::from_path("c:\\b.exe").unwrap()), 0, Vec::new())(Err("no".into()));
        launch_done(None, 0, Vec::new())(Ok(()));
        assert_eq!(
            take_launched(),
            vec![AppId::from_path("c:\\a.exe").unwrap()]
        );
        assert!(take_launched().is_empty());
    }
}
