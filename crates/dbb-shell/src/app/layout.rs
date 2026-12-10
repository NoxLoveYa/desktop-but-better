//! Creating, retiring and laying out the bars and docks, and the dock's message entry point.

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::SetTimer;

use crate::appbar::{self, RelayoutStep, Stall};
use crate::apps::{Delta as AppsDelta, Tracker};
use crate::bar::window::{BarWindow, Kind};
use crate::bar::Rect;
use crate::dock::placement;
use crate::dock::wm as dock_wm;
use crate::monitors::{self, MonitorDesc, Policy};
use crate::msgs::{self, *};

use super::{arm_relayout, App, Boot};

/// Animations play when Windows' "Animation effects" is on and `motion.animations` is on: Windows' off always wins.
pub(super) fn motion_on(windows: bool, motion: &dbb_config::Motion) -> bool {
    windows && motion.animations
}

impl App {
    /// The dock's messages (`dock::wm`), its timer and `TaskbarCreated`. Returns what the window tracker changed:
    /// the top bar follows `front` from here (W7b).
    pub(super) fn dock_message(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> AppsDelta {
        // The frame clock is too frequent to time; the others (the window tracker above all) name their steps when the
        // handler is slow (`trace::end_steps`).
        let timed = msg != dock_wm::FRAME;
        if timed {
            crate::trace::begin_steps();
        }
        let delta = self.dock_ui.on_message(
            &mut self.docks,
            &self.monitors,
            &mut self.apps,
            msg,
            wp.0,
            lp.0,
        );
        crate::trace::step("dock rest");
        // An open window list follows its app's windows (a closed one's card goes).
        if let (true, Some(tracker)) = (delta.dock, self.apps.as_ref()) {
            crate::popover::window_list::update(tracker.model());
        }
        self.sync_follow_after_slide();
        crate::trace::step("follow");
        if delta.front {
            self.sync_fronts();
            crate::trace::step("top bars");
        }
        // Media reads the running apps and their windows (count, foreground, starting): the dock's view. A front app or title
        // change alone (`delta.front`) changes none of it.
        if delta.dock {
            self.sync_media_fronts();
        }
        // An open Alt+Tab overlay follows the windows.
        self.on_switch_apps(delta);
        // An open launcher panel follows them too (the Windows section, the kill mode's names).
        self.on_launcher_apps(delta);
        if timed {
            crate::trace::end_steps(|| format!("dock message {msg:#x}"));
        }
        delta
    }

    /// The icon worker has results (`apps::icons::WM_APP_ICONS`): the shared cache is taken once, and everything that
    /// draws icons draws again: the docks, the open popup (window list, media popover, Alt+Tab cards) and the media item.
    pub(super) fn on_icons(&mut self) {
        if crate::apps::icons::shared().borrow_mut().pump().is_empty() {
            return;
        }
        self.dock_ui.on_icons(&mut self.docks);
        crate::popup::time_changed();
        self.top.on_icons(&mut self.top_bars, &self.settings);
    }

    /// The top bars show the front app of their monitor, from the tracker's model.
    pub(super) fn sync_fronts(&mut self) {
        if let Some(tracker) = self.apps.take() {
            self.sync_top_fronts(tracker.model());
            self.apps = Some(tracker);
        }
    }

    /// `UISettings.AnimationsEnabled` and `motion.animations` for the animations of the dock and the tray rows,
    /// `motion.speed` for the ones that start from now on, and `motion.fps_ratio` (the top bars read it from the settings).
    pub(super) fn sync_animations(&mut self) {
        let windows = self
            ._system
            .as_ref()
            .is_none_or(|s| s.snapshot().animations);
        let on = motion_on(windows, &self.settings.motion);
        self.dock_ui.set_speed(self.settings.motion.speed);
        self.dock_ui.set_fps_ratio(&self.settings.motion.fps_ratio);
        // The popups' motion (the launcher's open and close) takes the same limit.
        crate::popup::set_fps_ratio(self.settings.motion.fps_ratio.clone());
        self.dock_ui
            .set_animations(&mut self.docks, &self.monitors, on);
        // The top bars' tray rows follow the same setting.
        self.top
            .set_animations(&mut self.top_bars, &self.settings, on);
        // And the bars' slide and fade over a fullscreen app.
        self.sync_bars_motion(on);
        self.sync_follow_after_slide();
    }

    /// A slide that ended before its time (mode change, target gone) left the dock where it stood: follow's home is
    /// read again.
    pub(super) fn sync_follow_after_slide(&mut self) {
        if self.dock_ui.take_slide_cut() {
            self.update_follow();
        }
        // A slide pauses the dock's refraction source (it would follow a window that moves every frame, and the dock's
        // monitor changes half way); its end makes the source again for the monitor the dock is on.
        if self.dock_ui.take_slide_changed() {
            self.sync_refraction();
        }
    }

    pub(super) fn start_bars(&mut self) {
        crate::trace::mark("start_bars begins");
        crate::memtrace::snap("before the bars");
        self.apps = match crate::trace::timed("window tracker start", || {
            Tracker::start(self.hwnd.0 as isize, dock_wm::APPS)
        }) {
            Ok(t) => Some(t),
            Err(e) => {
                log::error!("window tracking: {e}; the dock shows pinned apps only");
                None
            }
        };
        self.take_accent();
        self.sync_animations();
        self.monitors = monitors::restrict(monitors::enumerate(), self.only_monitor.as_ref());
        log::info!(
            "monitors: {}",
            self.monitors
                .iter()
                .map(|m| format!(
                    "{} {}x{}@{} dpi {}{}",
                    m.device,
                    m.rect.width(),
                    m.rect.height(),
                    m.rect.left,
                    m.dpi,
                    if m.primary { " primary" } else { "" }
                ))
                .collect::<Vec<_>>()
                .join("; ")
        );
        // The windows are made now; their reservations, content and first frames follow one bar per turn of the loop
        // (`on_boot`), so the message loop keeps turning while explorer answers.
        crate::trace::timed("create the bars", || self.reconcile_bars());
        if crate::glass_window::warming() {
            // SAFETY: our own window and timer id; a one-shot, killed when the warm-up ends (`on_system`) or fires.
            unsafe {
                SetTimer(
                    Some(self.hwnd),
                    TIMER_WARM_DEADLINE,
                    crate::glass_window::WARM_SLOW_MS,
                    None,
                )
            };
        }
        self.boot = Some(Boot {
            next: 0,
            hung: false,
        });
        msgs::post_boot();
    }

    pub(super) fn policy(&self) -> Policy {
        Policy {
            top_bar_enabled: self.settings.top_bar.enabled,
            monitors: self.settings.monitors,
            dock_enabled: self.settings.dock.enabled,
            dock_monitor: self.settings.dock.monitor,
        }
    }

    pub(super) fn monitor(&self, device: &str) -> Option<&MonitorDesc> {
        self.monitors.iter().find(|m| m.device == device)
    }

    /// Creates, moves and destroys bars until they are the ones the settings and the monitors ask for, then lays
    /// everything out.
    pub(super) fn reconcile(&mut self) {
        self.reconcile_bars();
        self.layout_all();
        // The bars (or their monitors) changed: read the wallpaper under every strip.
        self.top.request_wallpaper();
    }

    /// The first half of [`reconcile`](Self::reconcile): the bars exist as the settings and monitors ask, not yet placed.
    fn reconcile_bars(&mut self) {
        let wanted = monitors::wanted(
            &self.monitors,
            &self.policy(),
            self.docks.first().map(|d| d.device.as_str()),
        );

        let (keep, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.top_bars)
            .into_iter()
            .partition(|b| wanted.top_bars.contains(&b.device));
        // The bars that retire stay listed (registered) until their turn: a `WM_ENDSESSION` inside an `ABM_REMOVE`
        // must find the others too.
        let n = keep.len();
        self.top_bars = keep;
        self.top_bars.extend(gone);
        while self.top_bars.len() > n {
            if let Some(bar) = self.top_bars.pop() {
                self.retire(bar);
            }
        }
        for device in &wanted.top_bars {
            if !self.top_bars.iter().any(|b| &b.device == device) {
                if let Some(bar) = self.create_bar(Kind::TopBar, device) {
                    self.top_bars.push(bar);
                }
            }
        }

        self.reconcile_docks(&wanted.docks);
    }

    /// Docks on the wanted devices. A dock whose monitor is no longer wanted takes over a wanted monitor that has none:
    /// it only moves and stays registered (S1b); otherwise docks are created, and those left over retire
    /// (`ABM_REMOVE`).
    fn reconcile_docks(&mut self, wanted: &[String]) {
        let have: Vec<String> = self.docks.iter().map(|d| d.device.clone()).collect();
        let plan = monitors::plan_docks(&have, wanted);
        let mut old = std::mem::take(&mut self.docks);
        let mut docks: Vec<BarWindow> = Vec::new();
        let take = |old: &mut Vec<BarWindow>, from: &str| {
            old.iter()
                .position(|d| d.device == from)
                .map(|i| old.remove(i))
        };
        let mut dead: Vec<BarWindow> = Vec::new();
        for device in wanted {
            if plan.keep.contains(device) {
                docks.extend(take(&mut old, device));
            } else if let Some((from, _)) = plan.moves.iter().find(|(_, to)| to == device) {
                // The monitor first: without it the dock stays in `old` and retires below.
                let Some(m) = self.monitors.iter().find(|m| &m.device == device) else {
                    continue;
                };
                let Some(mut dock) = take(&mut old, from) else {
                    continue;
                };
                log::info!("dock moves from {from} to {device}");
                let dpi = crate::bar::ui_dpi(m.dpi, self.settings.dock.scale);
                placement::move_to(&mut dock, m, &self.settings.dock, dpi);
                docks.push(dock);
            } else if plan.create.contains(device) {
                log::info!("dock on {device}");
                docks.extend(self.create_bar(Kind::Dock, device));
            }
        }
        for device in &plan.retire {
            dead.extend(take(&mut old, device));
        }
        // What the plan left over (a move that found no monitor) goes too: no bar is dropped without `retire`.
        dead.extend(old);
        // The dead docks stay listed (registered) until their turn (`WM_ENDSESSION` inside an `ABM_*` call).
        let n = docks.len();
        self.docks = docks;
        self.docks.extend(dead);
        while self.docks.len() > n {
            if let Some(gone) = self.docks.pop() {
                log::info!("dock on {} goes away", gone.device);
                self.retire(gone);
            }
        }
    }

    fn create_bar(&mut self, kind: Kind, device: &str) -> Option<BarWindow> {
        let m = self.monitor(device)?;
        let corner = Rect {
            left: m.rect.left,
            top: m.rect.top,
            right: m.rect.left + 1,
            bottom: m.rect.top + 1,
        };
        match crate::trace::timed_with(
            || format!("create {kind:?} on {device}"),
            || BarWindow::create(kind, device, &self.host, corner),
        ) {
            Ok(mut bar) => {
                bar.set_look(self.look_of(kind));
                Some(bar)
            }
            Err(e) => {
                log::error!("cannot create the {kind:?} on {device}: {e}");
                None
            }
        }
    }

    /// Tells the guard, takes the reservation back and destroys the pair.
    pub(super) fn retire(&mut self, bar: BarWindow) {
        if bar.announced {
            if let Some(g) = &self.guard {
                g.bar_removed(bar.hwnd());
            }
        }
        match bar.kind() {
            Kind::TopBar => self.top.forget(&bar.device),
            Kind::Dock => self.dock_ui.forget(bar.hwnd()),
        }
        drop(bar); // ABM_REMOVE, then the glass tree, then the windows
        self.publish_registered();
    }

    /// Reserves and places every bar. Cheap when nothing changed: one `QUERYPOS` per bar, no `SETPOS`.
    ///
    /// Once explorer did not answer one bar (hung, or no answer in time), the other bars that reserve do not call it: they
    /// keep their windows as placed and wait for the retry ([`Stall`]). A dock that does not reserve (`overlay`, `autohide`)
    /// never needs explorer's answer and is laid out and drawn anyway.
    pub(super) fn layout_all(&mut self) {
        let mut stall = Stall::default();
        for i in 0..self.top_bars.len() {
            stall.run_for(true, || self.layout_top(i));
        }
        self.prepare_docks();
        let dock_reserves = placement::reserves(self.settings.dock.space);
        for i in 0..self.docks.len() {
            stall.run_for(dock_reserves, || self.layout_dock(i));
        }
        self.finish_layout(stall.stalled());
    }

    /// Reserves and places top bar `i`; `true` when explorer's tray window is hung.
    pub(super) fn layout_top(&mut self, i: usize) -> bool {
        let Some(bar) = self.top_bars.get_mut(i) else {
            return false;
        };
        let Some(m) = self.monitors.iter().find(|m| m.device == bar.device) else {
            return false;
        };
        let what = crate::trace::label(|| format!("top bar layout + draw on {}", bar.device));
        crate::trace::timed(&what, || self.top.layout(bar, m, &self.settings)).wants_retry()
    }

    /// The items and settings are made once; every dock lays itself out from them.
    pub(super) fn prepare_docks(&mut self) {
        // The accent as `App::sync_accent` resolved it (a dock made later starts with it).
        self.dock_ui.set_accent(crate::accent::rgb());
        self.dock_ui
            .prepare(&self.settings.dock, self.apps.as_ref().map(Tracker::model));
    }

    /// Reserves and places dock `i`; `true` when explorer's tray window is hung.
    pub(super) fn layout_dock(&mut self, i: usize) -> bool {
        let Some(dock) = self.docks.get_mut(i) else {
            return false;
        };
        let Some(m) = self.monitors.iter().find(|m| m.device == dock.device) else {
            return false;
        };
        let what = crate::trace::label(|| format!("dock layout + draw on {}", dock.device));
        crate::trace::timed(&what, || self.dock_ui.layout(dock, m, &self.monitors)).wants_retry()
    }

    /// What follows the layout of the bars: the retry when explorer hung or did not answer (backing off: 1, 2, 4, 8, 16, 30 s,
    /// then one probe message to explorer's tray window, whose callback brings the layout back when explorer answers
    /// again), the guard's list, the z-order.
    pub(super) fn finish_layout(&mut self, hung: bool) {
        if hung {
            match self.relayout.next_step(|| appbar::explorer_id().map(|e| e.hwnd)) {
                RelayoutStep::Retry(ms) => {
                    log::warn!("explorer's tray window is hung or did not answer: reservations wait, retrying in {ms} ms");
                    arm_relayout(self.hwnd, ms);
                }
                RelayoutStep::Probe { explorer, generation } => {
                    if appbar::probe_explorer(explorer, generation) {
                        log::warn!("explorer still does not answer: no more timed retries; the layout runs when it answers a probe");
                    } else {
                        self.relayout.probe_failed();
                        log::warn!("explorer still does not answer and the probe could not be sent; waiting for ABN_POSCHANGED, TaskbarCreated or a work-area change");
                    }
                }
                RelayoutStep::Wait => log::debug!(
                    "explorer still does not answer: waiting for the probe, ABN_POSCHANGED, TaskbarCreated or a work-area change"
                ),
            }
        } else {
            self.relayout.reset();
        }
        self.sync_guard();
        self.apply_z_order();
        // The corner pixel wins over the bars and the dock's trigger: the corner windows go on top of them.
        self.corners.raise_all();
        // A bar may show only now: after the hung retry, `TaskbarCreated`, a monitor change, or at the end of the first
        // layout (`on_boot`). Nothing happens when the guard was told already.
        self.report_ready();
    }
}
