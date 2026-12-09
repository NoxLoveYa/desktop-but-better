//! Reactions to the system: monitors, explorer, fullscreen, foreground, theme and settings changes.

use std::time::Instant;

use dbb_win::comp::SystemWatch;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use crate::appbar;
use crate::apps::Tracker;
use crate::bar::render;
use crate::bar::window::Kind;
use crate::dock::dodge;
use crate::dock::wm as dock_wm;
use crate::fullscreen::{self, Move, Step};
use crate::monitors;
use crate::msgs::{self, *};
use crate::settings_watch;

use super::{arm_relayout, App, Quit};

impl App {
    pub(super) fn on_monitors(&mut self) {
        msgs::take_monitors();
        let display_changed = msgs::take_display_change();
        let new = monitors::restrict(monitors::enumerate(), self.only_monitor.as_ref());
        let changes = monitors::diff(&self.monitors, &new);
        self.monitors = new;
        // A display change is a long stall for the system: the Alt+Tab hook may have been dropped. A scale or work-area
        // change that moves no monitor (`WM_APP_MONITORS` also comes from a DPI change of one bar) leaves it alone.
        if display_changed || !changes.is_empty() {
            self.reinstall_switcher();
            self.admin_environment_changed();
            // A hover preview is placed for the old screens and is short-lived: it closes (it is not made again).
            self.dock_ui.hover_close(&mut self.docks);
        }
        if changes.is_empty() {
            return;
        }
        log::info!("monitors changed: {changes:?}");
        let set: Vec<&str> = self.monitors.iter().map(|m| m.device.as_str()).collect();
        self.fullscreen.retain(|d, _| set.contains(&d.as_str()));
        self.reconcile();
        self.restart_watchers();
        self.on_fullscreen();
        self.on_foreground();
        // Pinned popovers: closed with their monitor, laid out again for a new scale or arrangement.
        self.refresh_pinned();
        // A display change is a retry trigger for a refraction source that failed.
        self.retry_refraction();
    }

    pub(super) fn on_relayout_timer(&mut self) {
        // SAFETY: our own window and timer id.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_RELAYOUT) };
        self.layout_all();
    }

    /// Explorer handled the probe sent after the retries ran out: it answers again, so the bars are laid out. Posted by the
    /// probe's callback, so this runs on a turn of the loop, never inside that callback.
    pub(super) fn on_explorer_answered(&mut self, generation: u64) {
        if self.relayout.answered(generation) {
            log::info!("explorer answers again: laying the bars out");
            arm_relayout(self.hwnd, RELAYOUT_QUIET_MS);
        }
    }

    /// `TaskbarCreated`. Explorer restarted: it forgot every app bar, so `ABM_NEW` again for all of them, then the same
    /// strips. Any other sender (a rebroadcast, a DPI change): explorer is the same window and process, the registrations
    /// stand and only `SETPOS` is sent again.
    pub(super) fn on_taskbar_created(&mut self) {
        let explorer = appbar::explorer_id();
        log::info!("TaskbarCreated: explorer is {explorer:?}; the bars register again unless it is the one they registered with");
        self.relayout.restart(); // a new explorer: the retries start from the short wait again, an old probe is forgotten
        for bar in self.top_bars.iter_mut().chain(self.docks.iter_mut()) {
            bar.appbar.taskbar_created(explorer);
        }
        self.dock_message(dock_wm::TASKBAR, WPARAM(0), LPARAM(0));
        self.layout_all();
        // The media service may have lost its manager with the shell: it asks again (a channel send).
        crate::media::refresh();
    }

    pub(super) fn on_fullscreen(&mut self) {
        msgs::take_fullscreen();
        self.judge_fullscreen();
        self.apply_z_order();
        self.update_follow();
    }

    /// Judges every monitor again by its front window (`fullscreen::evaluate`) and moves its state. `true`: the z-order of
    /// the bars must be applied again: a monitor got a fullscreen app (its bars drop out of topmost), or Start opened on
    /// one (its bars come back at once). A monitor that lost its app otherwise waits for the restore timer.
    fn judge_fullscreen(&mut self) -> bool {
        let reading = self.read_windows();
        self.judge_fullscreen_with(&reading)
    }

    /// The foreground window and the front window of each monitor, read once (a handful of calls) for whoever needs them.
    fn read_windows(&self) -> fullscreen::Reading {
        fullscreen::Reading::read(&self.monitors, self.apps.as_ref().map(Tracker::model))
    }

    /// [`App::judge_fullscreen`] on a reading made by the caller.
    fn judge_fullscreen_with(&mut self, reading: &fullscreen::Reading) -> bool {
        let by = reading.judge_by(&self.monitors);
        let now: Vec<bool> = by.iter().map(Option::is_some).collect();
        // The Alt+Tab hook is off while a fullscreen app is in front (unless `switcher.in_fullscreen`).
        self.feed_switcher(&now);
        // The admin helper's automatic update waits while a fullscreen app is in front (its UAC prompt would pull it out).
        crate::apps::admin::fullscreen_changed(now.contains(&true));
        let (mut start_timer, mut hide) = (false, false);
        let at = Instant::now();
        let facts = self.summon_facts();
        // The bars that come or go with a summon move (`bars_anim`); every other change is instant.
        let mut moves = Vec::new();
        for (m, by) in self.monitors.iter().zip(by) {
            let state = self.fullscreen.entry(m.device.clone()).or_default();
            let reach = fullscreen::Reach::of(by.map(|(_, s)| s), reading.focus_kept());
            let start_here = reading.start() == Some(m.handle);
            let was_summoned = state.summoned();
            // Start or our launcher open on this monitor, the cursor on it: its bars come back over the game at once, no
            // restore delay (`fullscreen::summon`).
            match state.observe_panel(facts.input(reach, m.rect, start_here)) {
                Step::Hide => {
                    log::info!(
                        "fullscreen app on {}: bars drop out of topmost{}",
                        m.device,
                        fullscreen::describe_verdict(by)
                    );
                    if was_summoned {
                        moves.push((m.device.clone(), Move::Out));
                    }
                    hide = true;
                }
                Step::Restore => {
                    log::info!(
                        "{} opened on {}: bars topmost at once",
                        if state.summoned() {
                            "the launcher"
                        } else {
                            "Start"
                        },
                        m.device
                    );
                    if state.summoned() {
                        moves.push((m.device.clone(), Move::In));
                    }
                    hide = true;
                }
                Step::StartRestore => {
                    // This monitor's delay runs from now, whatever the others' timers were doing.
                    state.arm(at);
                    start_timer = true;
                }
                _ => {}
            }
        }
        self.note_bar_moves(moves);
        if start_timer {
            self.arm_restore_timer(at);
        }
        // The mouse hook and the auto-hiding docks follow Start and the summon.
        self.sync_summon(reading.start(), facts.cursor);
        hide
    }

    /// Arms the one restore timer for the earliest delay of any monitor (a timer that is set again restarts, so it is
    /// never set for a later one than the earliest still waiting).
    fn arm_restore_timer(&self, now: Instant) {
        let deadlines = self
            .fullscreen
            .values()
            .filter_map(|s| s.restore_deadline());
        if let Some(ms) = fullscreen::next_restore_ms(deadlines, now) {
            msgs::set_timer(TIMER_FULLSCREEN_RESTORE, ms);
        }
    }

    /// The foreground window changed, moved, hid or showed (the fullscreen watcher's hooks), the window model changed (a
    /// window came, went, was minimised or moved to another monitor), or the docks or monitors changed: the auto-hiding
    /// docks judge whether the front window of their monitor covers them (`dock::dodge`), and every monitor is judged for a
    /// fullscreen app again by its own front window (`fullscreen::judge`): a game that was behind the focus when it ended or
    /// was minimised is noticed here, the foreground hooks never hear of it.
    pub(super) fn on_foreground(&mut self) {
        msgs::take_foreground();
        // One read of the windows for both rules.
        let reading = self.read_windows();
        if self.judge_fullscreen_with(&reading) {
            self.apply_z_order();
            self.update_follow();
        }
        self.sync_start_open(reading.start());
        self.read_foreground(&reading);
        // A maximise or snap (shell hook): the rectangle may not be final yet, read once more shortly. One-shot, set
        // only by those messages.
        if msgs::take_foreground_settle() {
            // SAFETY: our own window and timer id; setting it again restarts it.
            unsafe {
                SetTimer(
                    Some(self.hwnd),
                    TIMER_FOREGROUND_SETTLE,
                    FOREGROUND_SETTLE_MS,
                    None,
                )
            };
        }
    }

    /// Start opened or closed (the foreground window is or was its host): the hover labels of the docks hide and come back,
    /// and a dock menu that waited for Start to close opens (`dock::start_gate`). The auto-hiding dock on Start's monitor
    /// slides in while Start is open and goes back to its own rule when it closes (`dock::autohide`, `sync_summon`).
    /// `start`: the monitor Start is on, from the reading of this foreground event.
    fn sync_start_open(&mut self, start: Option<isize>) {
        let open = start.is_some();
        crate::dock::menus::on_foreground(open);
        if crate::dock::start_gate::set_start_open(open) != open {
            self.dock_ui.start_changed(&mut self.docks, !open, open);
        }
    }

    /// The second read of [`App::on_foreground`].
    pub(super) fn on_foreground_settle_timer(&mut self) {
        // SAFETY: our own window and timer id.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_FOREGROUND_SETTLE) };
        if !self.docks.is_empty() {
            let reading = self.read_windows();
            self.read_foreground(&reading);
        }
    }

    /// Hands the docks the front windows of `reading`.
    fn read_foreground(&mut self, reading: &fullscreen::Reading) {
        // Read in every mode, not only `autohide`: a dock switched into it later finds the answer in the cache.
        if !self.docks.is_empty() {
            if self.apps.is_none() {
                // Without the tracker there is no front window for a monitor the focus is not on: a dock there is judged
                // by the foreground window alone. Said once, not at every read.
                static NO_TRACKER: std::sync::Once = std::sync::Once::new();
                NO_TRACKER.call_once(|| log::warn!("dock cover: no window tracker; only the foreground window decides when a dock hides"));
            }
            self.dock_ui
                .set_front(&mut self.docks, dodge::read(reading.behind(&self.monitors)));
        }
    }

    pub(super) fn on_restore_timer(&mut self) {
        // SAFETY: our own window and timer id.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_FULLSCREEN_RESTORE) };
        let now = fullscreen::evaluate(&self.monitors, self.apps.as_ref().map(Tracker::model));
        let at = Instant::now();
        for (m, now) in self.monitors.iter().zip(now) {
            if let Some(state) = self.fullscreen.get_mut(&m.device) {
                // A monitor whose delay has not ended yet waits for the timer armed below.
                if state.delay_over(at) && state.restore_due(now) == Step::Restore {
                    log::info!("fullscreen app left {}: bars topmost again", m.device);
                }
            }
        }
        self.arm_restore_timer(at);
        self.apply_z_order();
        self.update_follow();
    }

    /// A lost GPU device (a driver reset, another adapter for the display): every holder of the old device lets go (the
    /// bars whether placed or not, the popups, the parked ones, their sources), and only then the worker makes the new
    /// one. D3D12 refuses a second device for an adapter while the removed one is referenced.
    fn replace_lost_device(&mut self) {
        if !crate::glass_window::device_lost() {
            return;
        }
        for bar in self.top_bars.iter_mut().chain(self.docks.iter_mut()) {
            bar.glass().drop_gpu();
        }
        let popups_let_go = crate::popup::drop_gpu();
        crate::glass_window::rebuild_lost_device(true);
        // What still holds the old device (a popup list in use, a source thread that ends silently) is looked at again
        // shortly; the ones that post a message wake the replacement sooner. The 60 s warm-up deadline bounds the wait
        // (`on_warm_deadline`: the UI restarts).
        if !popups_let_go || crate::glass_window::waiting_for_holders() {
            // SAFETY: our own window and timer id; a one-shot, killed when it fires.
            unsafe {
                SetTimer(
                    Some(self.hwnd),
                    TIMER_REPLACE_RETRY,
                    crate::glass_window::REPLACE_RETRY_MS,
                    None,
                )
            };
        }
    }

    /// The retry timer of a replacement that waits for holders of the old device ([`App::replace_lost_device`]).
    pub(super) fn on_replace_retry_timer(&mut self) {
        // SAFETY: our own window and timer id; a one-shot.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_REPLACE_RETRY) };
        self.replace_lost_device();
    }

    /// A warm-up starts (or starts again): its deadlines run from now (`on_warm_deadline`).
    fn arm_warm_deadline(&mut self) {
        self.warm_slow_seen = false;
        // SAFETY: our own window and timer id; a one-shot, killed when the warm-up ends or fires.
        unsafe {
            SetTimer(
                Some(self.hwnd),
                TIMER_WARM_DEADLINE,
                crate::glass_window::WARM_SLOW_MS,
                None,
            )
        };
    }

    pub(super) fn on_system(&mut self) {
        use crate::glass_window::WarmFailure;
        let running_before = crate::glass_window::warm_running();
        // A warm-up that failed is started again once; the second failure ends the UI (never a device made on this thread).
        match crate::glass_window::settle_warm_failure() {
            WarmFailure::None => {}
            WarmFailure::Retried => self.arm_warm_deadline(),
            WarmFailure::Failed => {
                // SAFETY: our own window and timer id.
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_WARM_DEADLINE) };
                // A device that cannot be replaced after a reset is the driver's trouble: the restart (exit 3) is not
                // counted by the guard, a fatal exit would spend its crash budget.
                if crate::glass_window::replacing() {
                    log::error!("GPU device lost and not replaced: the UI restarts");
                    self.quit(Quit::Restart);
                } else {
                    self.quit(Quit::Fatal);
                }
                return;
            }
        }
        self.replace_lost_device();
        self.glass_env = render::Env::read(
            self._system.as_ref().map(SystemWatch::snapshot),
            self.energy_saver,
        );
        log::debug!(
            "system settings: {:?}; device lost: {}",
            self.glass_env,
            crate::glass_window::device_lost()
        );
        if !crate::glass_window::warming() {
            // SAFETY: our own window and timer id; killing a timer that is not set fails, which is fine.
            let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_WARM_DEADLINE) };
        }
        // The Windows accent and high contrast (highlights are off in it) before the bars draw again below.
        self.take_accent();
        let (top_look, dock_look) = (self.look_of(Kind::TopBar), self.look_of(Kind::Dock));
        // The environment first (transparency, high contrast, energy saver may end refraction), then each bar's refresh,
        // which also retries a source that failed.
        self.sync_refraction();
        for bar in self.top_bars.iter_mut().chain(self.docks.iter_mut()) {
            let look = if bar.kind() == Kind::TopBar {
                top_look
            } else {
                dock_look
            };
            let what =
                crate::trace::label(|| format!("apply_system on {:?} {}", bar.kind(), bar.device));
            crate::trace::timed(&what, || bar.apply_system(look));
        }
        // A warm-up that started in this pass (a lost device is being replaced, or waits for its holders) has its
        // deadlines too: a rebuild that hangs ends the UI like a stuck first warm-up. One that ran before keeps the
        // deadline it has, and a loss arms it once, whatever the number of passes the holders letting go cause.
        if crate::glass_window::warm_deadline_due(running_before) {
            self.arm_warm_deadline();
        }
        // The text and plate colours follow the scheme.
        crate::trace::timed("top.refresh", || {
            self.top.refresh(&mut self.top_bars, &self.settings)
        });
        crate::trace::timed("dock on_look", || self.dock_ui.on_look(&mut self.docks));
        self.sync_animations();
        // A system change (theme, transparency, high contrast) reaches an open popup too.
        self.sync_popup_look();
        // High contrast on or off, or another theme: the popovers read its colours when they were built, so a pinned one
        // (it outlives the change) is made again if they differ. Nothing is done when no popover is pinned.
        self.refresh_pinned();
        // The end of the GPU warm-up lands here too: a popup opened meanwhile draws its overlay now.
        crate::popup::redraw();
        self.report_ready();
        self.open_boot_popover();
    }

    /// The settings folder changed: re-read the file and apply the difference (7.1).
    pub(super) fn on_settings_signal(&mut self) {
        crate::trace::count("settings-signal", 0);
        let Some(watch) = &self.watch else { return };
        let keys = watch.on_signal(&mut self.settings);
        self.apply_settings(&keys);
    }

    fn apply_settings(&mut self, keys: &[String]) {
        let plan = settings_watch::plan(keys);
        if plan.bars {
            self.reconcile();
            self.restart_watchers();
            self.on_fullscreen();
            self.on_foreground();
        } else if plan.layout {
            self.layout_all();
            // A taller or smaller strip covers other pixels of the wallpaper.
            if keys
                .iter()
                .any(|k| k == "top_bar.scale" || k == "top_bar.height_px")
            {
                self.top.request_wallpaper();
            }
        }
        if plan.look {
            let (top_look, dock_look) = (self.look_of(Kind::TopBar), self.look_of(Kind::Dock));
            for bar in self.top_bars.iter_mut().chain(self.docks.iter_mut()) {
                bar.set_look(if bar.kind() == Kind::TopBar {
                    top_look
                } else {
                    dock_look
                });
            }
            // `glass.mode` is one of the keys: refraction starts or stops here.
            self.sync_refraction();
            self.top.refresh(&mut self.top_bars, &self.settings);
            self.dock_ui.on_look(&mut self.docks);
            self.sync_popup_look();
        }
        if keys.iter().any(|k| k == "top_bar.volume") {
            self.sync_audio();
        }
        if keys.iter().any(|k| k == "top_bar.network") {
            self.sync_network();
        }
        if keys.iter().any(|k| k == "top_bar.media") {
            self.sync_media();
        }
        if keys.iter().any(|k| k == "top_bar.battery") {
            self.sync_battery();
        }
        if keys.iter().any(|k| k == "top_bar.tray") {
            self.sync_tray();
        } else if keys.iter().any(|k| k == "top_bar.tray_expanded") {
            // The chevron wrote it (the bars show it already) or the file was edited: the row shows or hides its icons.
            self.top.on_tray(&mut self.top_bars, &self.settings);
        }
        // What the top bar shows: the title, the notification icon, the clock format.
        if keys.iter().any(|k| {
            k.starts_with("clock.")
                || k == "top_bar.window_title"
                || k == "top_bar.notification_icon"
        }) {
            self.top.on_settings(&mut self.top_bars, &self.settings);
            // The tab title watcher runs only while the title is shown: it starts or stops with the setting.
            self.sync_fronts();
        }
        self.apply_hooks(keys);
    }

    /// The keys that only a live state reads (`settings_watch::plan` has nothing for them).
    fn apply_hooks(&mut self, keys: &[String]) {
        let hooks = settings_watch::hooks(keys);
        if hooks.bounce {
            self.dock_ui.set_bounce(self.settings.dock.bounce);
        }
        if hooks.hover_previews {
            self.dock_ui
                .set_hover_previews(&mut self.docks, self.settings.dock.hover_previews);
        }
        if hooks.reveal_zone {
            self.dock_ui
                .set_reveal_zone(self.settings.dock.reveal_zone_px);
        }
        if hooks.motion {
            self.sync_animations();
        }
        if hooks.accent {
            self.sync_accent();
        }
        if hooks.switcher {
            self.sync_switcher();
        }
        if hooks.launcher {
            self.sync_launcher();
        }
        if hooks.admin_windows {
            self.sync_admin();
        }
    }

    /// The dbb menu's "Show Windows taskbar": the guard owns the taskbar, so it is asked. Nothing without a guard.
    pub(super) fn reveal_taskbar(&self, point: Option<(i32, i32)>) {
        if let Some(g) = &self.guard {
            g.reveal_taskbar(point);
        }
    }
}
