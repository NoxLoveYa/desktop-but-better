//! `impl DockUi`: the entry points `app.rs` calls and the messages it routes.

use std::rc::Rc;
use std::time::Instant;

use dbb_config::{Dock, FpsRatio};
use dbb_win::frame_clock::{Frame as ClockFrame, FrameClock, FrameClockOptions};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::{KillTimer, SetTimer},
};

use super::shared::{take_launched, Shared};
use super::{each, Clock, DockUi, View, TIMER_SLACK};
use crate::anim::ClockControl;
use crate::appbar::Placed;
use crate::apps::icons;
use crate::apps::{Delta, Model, Tracker};
use crate::bar::window::BarWindow;
use crate::dock::dodge;
use crate::dock::start_gate::{self, LabelStep};
use crate::dock::{input, trigger, wm};
use crate::glass_window::{self};
use crate::monitors::MonitorDesc;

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
                icons: icons::shared(),
                settings: Dock::default(),
                accent: crate::dock::render::DEFAULT_ACCENT,
                apps: Vec::new(),
                slots: Vec::new(),
                reordered: false,
                slide_cut: false,
                front: dodge::Fronts::default(),
                monitors: Vec::new(),
                preview: Default::default(),
                extras: Default::default(),
            },
            views: Vec::new(),
            animations: true,
            speed: 1.0,
            fps_ratio: FpsRatio::default(),
            dev_label: None,
            timer_at: None,
            icon_sizes: Vec::new(),
            preview_timer_at: None,
        }
    }

    /// `--show-label <item>`: the docks made from now on show that item's label without a hover.
    pub fn set_dev_label(&mut self, item: Option<usize>) {
        self.dev_label = item;
    }

    /// The accent colour the docks take for `dock.indicator_color = accent`; drawn from the next frame (`on_look` draws
    /// at once). `true` when it differs from the one the docks had.
    pub fn set_accent(&mut self, rgb: [f32; 3]) -> bool {
        let changed = self.shared.accent != rgb;
        self.shared.accent = rgb;
        for v in &mut self.views {
            v.accent = rgb;
        }
        changed
    }

    /// `motion.speed`: animations of the docks started from now on play `k` times as fast (`Animator::set_speed`); the
    /// views made later take it too.
    pub fn set_speed(&mut self, k: f32) {
        self.speed = k;
        for v in &mut self.views {
            v.animator.set_speed(k);
        }
    }

    /// `motion.fps_ratio`: from the next frame each dock draws at most its ratio of its monitor's refresh rate.
    pub fn set_fps_ratio(&mut self, ratio: &FpsRatio) {
        self.fps_ratio.clone_from(ratio);
    }

    /// `dock.bounce`: whether an app that starts bounces. A bounce that runs is left to end with the app's start.
    pub fn set_bounce(&mut self, on: bool) {
        self.shared.settings.bounce = on;
    }

    /// Before the docks are laid out (once per pass, whatever their number): the settings and the apps the items come
    /// from, and the items built from them.
    pub fn prepare(&mut self, settings: &Dock, model: Option<&Model>) {
        self.shared.settings = settings.clone();
        if let Some(m) = model {
            self.shared.apps = m.apps();
        }
        self.shared.rebuild();
        self.sync_extras();
    }

    /// Reserves the strip of `bar`, sizes and places its window for the items and settings of [`DockUi::prepare`], and
    /// draws. Everything is laid out at the monitor's DPI times `dock.scale` (`bar::ui_dpi`). Called for every dock on
    /// every relayout (settings, monitor, explorer); the first call of a bar makes its view.
    pub fn layout(
        &mut self,
        bar: &mut BarWindow,
        monitor: &MonitorDesc,
        monitors: &[MonitorDesc],
    ) -> Placed {
        self.shared.set_monitors(monitors);
        let at = match self.views.iter().position(|v| v.bar == bar.hwnd()) {
            Some(i) => i,
            None => {
                self.views.push(View::new(
                    self.app_hwnd,
                    self.clock.clone(),
                    self.animations,
                    bar,
                ));
                let view = self.views.last_mut().expect("just pushed");
                view.dev_label = self.dev_label;
                view.animator.set_speed(self.speed);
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
            // So does a hover preview above it.
            self.preview_forget();
        }
        self.retain_icons();
        self.sync_timer();
    }

    // --- autohide ------------------------------------------------------------------------------------------------

    /// The one leave timer of the auto-hiding docks is set for the earliest `leave_at` of any dock, or killed when none
    /// has one. Called after everything that can change a `leave_at`; cheap when nothing did.
    pub(super) fn sync_timer(&mut self) {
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

    /// The menu the dock asked for did not open: no popup will tell when it closes.
    pub fn menu_closed(&mut self, bars: &mut [BarWindow]) {
        // Read once: the menu had the mouse, so a dock may not have heard the cursor leave (no input is sent).
        let cursor = dbb_win::input::cursor_pos();
        let sh = &mut self.shared;
        each(&mut self.views, bars, |v, b| {
            v.menu_held = false;
            if v.state.inside && !v.cursor_on_glass(b, cursor) {
                v.on_mouse(sh, b, input::Mouse::new(input::Kind::Leave, 0.0, 0.0));
            }
            v.sync_hold(b);
        });
        self.sync_timer();
        // A grace that the leave above started (the preview stayed open under the menu) needs its timer.
        self.run_preview(bars);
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

    /// The shared icon cache drops the pixel sizes the docks no longer draw (monitors with another scale ask for another
    /// size). It is the whole app's cache, so the sizes of the others stay: only what the docks asked before goes.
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
        let gone: Vec<u32> = self
            .icon_sizes
            .iter()
            .copied()
            .filter(|px| !sizes.contains(px))
            .collect();
        if !gone.is_empty() {
            self.shared
                .icons
                .borrow_mut()
                .forget_px(icons::Asker::Dock, &gone);
        }
        self.icon_sizes = sizes;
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
    pub(super) fn sync_views(&mut self, bars: &mut [BarWindow]) {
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

    /// The icon worker delivered (the app pumped the shared cache): the docks draw the icons that arrived.
    pub fn on_icons(&mut self, bars: &mut [BarWindow]) {
        let sh = &mut self.shared;
        each(&mut self.views, bars, |v, b| v.on_icons(sh, b));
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
            if v.input_hwnd != window {
                return;
            }
            let cursor = dbb_win::input::cursor_pos();
            // Not the dock's: the system's echo of a hiding window; a press in the strip under the glass; the leave of the
            // cursor going on to the trigger, still in the dock's hover area (`View::is_handover`).
            let window = b.glass().rect();
            if !(v.is_echo(cursor, m) || v.eats_strip_click(m) || v.is_handover(m, window, cursor))
            {
                v.on_mouse(sh, b, m);
            }
        });
        self.after_mouse(bars);
    }

    /// What follows a mouse message the docks took: the drop of a drag changed the items (and `dock.pinned`), so the other
    /// docks follow; the hover preview and the leave timer are brought up to date.
    pub(super) fn after_mouse(&mut self, bars: &mut [BarWindow]) {
        if std::mem::take(&mut self.shared.reordered) {
            self.sync_views(bars);
        }
        self.run_preview(bars);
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
                self.preview_dock_check(bars);
                self.sync_timer();
                Delta::default()
            }
            wm::PREVIEW => {
                self.on_preview_signal(bars, wparam, lparam as u64);
                Delta::default()
            }
            wm::PREVIEW_TIMER => {
                self.on_preview_timer(bars);
                Delta::default()
            }
            wm::TRIGGER => {
                self.on_trigger(bars, wparam, trigger::Event::from_lparam(lparam));
                Delta::default()
            }
            wm::TRIGGER_BUTTON => {
                let (window, msg) = crate::glass_window::unpack_input(wparam);
                // The band is a window of ours that never activates and its press does not go through `App::on_input`:
                // it closes a panel that holds no mouse capture (the launcher's) the same way.
                crate::glass_window::around_press(
                    msg,
                    crate::popup::dismiss_unheld,
                    crate::top_bar::set_press_through,
                    || self.on_trigger_button(bars, window, msg, lparam),
                );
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
                // A stack's popover that closed ends its folder watch; the bin's menu that closed reads the state again.
                self.extras_popup_closed();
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
        let frame = ClockFrame::from_message(WPARAM(wparam), LPARAM(lparam));
        let (sh, ratio) = (&mut self.shared, &self.fps_ratio);
        each(&mut self.views, bars, |v, b| {
            if v.animator.is_animating() {
                // Each dock's own monitor: its ratio and its refresh rate (both known at the tick, nothing is polled).
                // A monitor that is gone (0) keeps no limit.
                let hz = monitors
                    .iter()
                    .find(|m| m.device == b.device)
                    .map_or(0, |m| m.refresh_hz);
                v.limit
                    .set(dbb_config::effective_ratio(ratio.get(&b.device), hz), hz);
                v.on_frame(sh, b, monitors, frame);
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
