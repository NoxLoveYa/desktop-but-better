//! The first layout one bar per turn, the guard hand-shake, z-order and the GPU warm-up deadline.

use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use crate::appbar::Stall;
use crate::bar::window::{BarWindow, Kind};
use crate::dock::placement;
use crate::fullscreen::FullscreenState;
use crate::monitors;
use crate::msgs::{self, *};

use super::{App, Quit, REGISTERED};

impl App {
    /// One step of the first layout (`start_bars`): one bar per turn of the message loop, so the UI thread never holds
    /// a handler for the whole start-up (explorer's round trips for one reservation take 5 to 100 ms). The last step
    /// does what `reconcile` and `start_bars` do after a layout.
    pub(super) fn on_boot(&mut self) {
        let Some(mut boot) = self.boot.take() else {
            return;
        };
        let (tops, bars) = (self.top_bars.len(), self.top_bars.len() + self.docks.len());
        let mut stall = Stall::new(boot.hung);
        if boot.next < tops {
            stall.run_for(true, || self.layout_top(boot.next));
        } else if boot.next < bars {
            if boot.next == tops {
                self.prepare_docks();
            }
            let dock_reserves = placement::reserves(self.settings.dock.space);
            stall.run_for(dock_reserves, || self.layout_dock(boot.next - tops));
        }
        boot.hung = stall.stalled();
        // This bar is registered with explorer now (`ABM_NEW`): the guard and `WM_ENDSESSION` must know it before the
        // next step, not only after the last one.
        self.sync_guard();
        boot.next += 1;
        // One more step after the last bar: what follows a layout.
        if boot.next <= bars {
            self.boot = Some(boot);
            msgs::post_boot();
            return;
        }
        if self.docks.is_empty() {
            self.prepare_docks();
        }
        self.finish_layout(boot.hung);
        // The bars exist: read the wallpaper under every strip.
        self.top.request_wallpaper();
        crate::trace::timed("sync fronts", || self.sync_fronts());
        self.restart_watchers();
        self.on_fullscreen();
        self.on_foreground();
        crate::trace::mark("start_bars ends");
        self.open_boot_popover();
    }

    /// `--open-popover`: once the first layout is done and the GPU is ready (a popup draws its overlay on first show).
    pub(super) fn open_boot_popover(&mut self) {
        if self.boot.is_none() && !crate::glass_window::warming() {
            // The pinned ones first: the popover `--open-popover` opens is a normal one and takes the foreground.
            for kind in std::mem::take(&mut self.boot_pins) {
                self.open_dev_popover(kind, true);
            }
            if let Some(kind) = self.boot_popover.take() {
                self.open_dev_popover(kind, false);
            }
        }
    }

    /// `DBB_APPBAR_ADD` for bars that just registered, `DBB_APPBAR_DEL` for bars that stopped reserving.
    pub(super) fn sync_guard(&mut self) {
        let guard = self.guard.as_ref();
        for bar in self.top_bars.iter_mut().chain(self.docks.iter_mut()) {
            let registered = bar.appbar.is_registered();
            if bar.reserves && registered && !bar.announced {
                if let Some(g) = guard {
                    g.bar_added(bar.hwnd());
                }
                bar.announced = true;
            } else if !bar.reserves && bar.announced {
                if let Some(g) = guard {
                    g.bar_removed(bar.hwnd());
                }
                bar.announced = false;
            }
        }
        self.publish_registered();
    }

    pub(super) fn publish_registered(&self) {
        if let Ok(mut list) = REGISTERED.lock() {
            *list = self
                .top_bars
                .iter()
                .chain(self.docks.iter())
                .filter(|b| b.appbar.is_registered())
                .map(BarWindow::hwnd)
                .collect();
        }
    }

    fn our_windows(&self) -> Vec<isize> {
        self.top_bars
            .iter()
            .chain(self.docks.iter())
            .flat_map(BarWindow::hwnds)
            .collect()
    }

    pub(super) fn restart_watchers(&mut self) {
        let ours = self.our_windows();
        self.watchers.restart(&self.monitors, &ours);
    }

    /// Bars of a monitor with a fullscreen app are out of topmost; all others topmost. The bars of a summon come and go
    /// with a motion (`bars_anim`): they are topmost while it runs.
    pub(super) fn apply_z_order(&mut self) {
        let clock = if self.bars_anim.has_moves() {
            self.top.frame_clock()
        } else {
            None
        };
        for bar in self.top_bars.iter_mut().chain(self.docks.iter_mut()) {
            let hidden = self
                .fullscreen
                .get(&bar.device)
                .is_some_and(FullscreenState::hidden);
            // A dock with its own reveal comes up with it, not with a slide of ours.
            let slides_in = bar.kind() == Kind::TopBar || !self.dock_ui.autohides(bar);
            self.bars_anim
                .settle(bar, !hidden, slides_in, clock.as_ref());
            // An auto-hiding dock has no reveal trigger on a monitor with a fullscreen app.
            if bar.kind() == Kind::Dock {
                self.dock_ui.set_fullscreen(bar, hidden);
            }
        }
        let live = self
            .top_bars
            .iter()
            .chain(self.docks.iter())
            .map(BarWindow::hwnd);
        self.bars_anim.end_pass(live);
        // A fullscreen app on a monitor sends its bars back to option B (refraction paused), and its end resumes it.
        self.sync_refraction();
        // Pinned popovers stay above windows like the bars, and go off the screen with a fullscreen app on their monitor.
        self.sync_pinned();
        // The corner windows hide on a monitor with a fullscreen app and come back with the bars.
        self.sync_corner_fullscreen();
        // The stats read while a bar that shows them is not behind a fullscreen app (`stats::visible_bar`).
        self.sync_stats_gate();
    }

    /// `DBB_UI_READY`, once: a bar is on the screen (or there is none to show), so the guard may hide the Windows
    /// taskbar. Until then it keeps it: a cold GPU start can take 20 s without any bar.
    ///
    /// Called wherever a bar can appear: the end of every layout (`finish_layout`: the first one, a retry after explorer
    /// hung, `TaskbarCreated`, a monitor change) and the end of the GPU warm-up (`on_system`). "None to show" is what the
    /// settings and monitors ask for (`monitors::wanted`), not how many bars exist: a bar that could not be made is not
    /// "none wanted". Without any monitor nothing can show either, so that is not ready.
    pub(super) fn report_ready(&mut self) {
        if self.ready.sent {
            return;
        }
        let dock_now = self.docks.first().map(|d| d.device.as_str());
        let nothing_to_show = monitors::none_wanted(&self.monitors, &self.policy(), dock_now);
        let shown = self
            .top_bars
            .iter()
            .chain(self.docks.iter())
            .filter(|b| b.is_shown())
            .count();
        if !self.ready.poll(self.boot.is_some(), nothing_to_show, shown) {
            return;
        }
        crate::trace::mark("a bar is visible: the guard may hide the Windows taskbar");
        if let Some(g) = &self.guard {
            g.ui_ready(self.hwnd.0 as isize);
        }
        // The first layout is over: the launcher's apps thread may start (it would compete with the bars' first frames).
        self.launcher_ui_ready();
    }

    /// The GPU warm-up is still running at a deadline. A slow one (a cold driver cache took 17.5 s) is waited for off the
    /// UI thread, never replaced by a device made here: the UI thread must keep answering the guard's `WM_NULL` check
    /// and explorer's messages. Meanwhile the guard keeps the Windows taskbar, because it hides it only when a bar is
    /// visible (`report_ready`). One that is stuck ends the UI with an error: the guard starts a new one or gives up.
    pub(super) fn on_warm_deadline(&mut self) {
        use crate::glass_window::WarmStep;
        // SAFETY: our own window and timer id.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_WARM_DEADLINE) };
        match crate::glass_window::warm_step(crate::glass_window::warming(), self.warm_slow_seen) {
            WarmStep::Over => {}
            WarmStep::Slow { rearm_ms } => {
                self.warm_slow_seen = true;
                if crate::glass_window::waiting_for_holders() {
                    log::warn!(
                        "GPU device lost: still waiting after {} ms for what holds the old device to let go; the Windows taskbar stays until a bar shows",
                        crate::glass_window::WARM_SLOW_MS
                    );
                } else {
                    log::warn!(
                        "GPU warm-up still running after {} ms: waiting for it off the UI thread; the Windows taskbar stays until a bar shows",
                        crate::glass_window::WARM_SLOW_MS
                    );
                }
                // SAFETY: our own window and timer id; a one-shot, killed when the warm-up ends (`on_system`) or fires.
                unsafe { SetTimer(Some(self.hwnd), TIMER_WARM_DEADLINE, rearm_ms, None) };
            }
            WarmStep::Fatal => {
                crate::glass_window::abandon_warm_up();
                // A lost device that is not replaced in time (a holder that never lets go, a worker stuck in the
                // driver) is the driver's trouble: the restart (exit 3) is not counted as a crash by the guard, a fatal
                // exit would spend its budget. A first warm-up that is stuck still ends with the error exit.
                if crate::glass_window::device_lost() || crate::glass_window::replacing() {
                    log::error!(
                        "GPU device lost and not replaced after {} ms: the UI restarts",
                        crate::glass_window::WARM_FATAL_MS
                    );
                    self.quit(Quit::Restart);
                } else {
                    log::error!(
                        "GPU warm-up still running after {} ms: it is stuck; the UI leaves",
                        crate::glass_window::WARM_FATAL_MS
                    );
                    self.quit(Quit::Fatal);
                }
            }
        }
    }

    /// `--simulate-removal`: the glass device is removed once, as a driver reset does; the device watch then drives the
    /// rebuild (docs/shell-design.md 5.7).
    pub(super) fn on_sim_removal_timer(&mut self) {
        // SAFETY: our own window and timer id; a one-shot.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_SIM_REMOVAL) };
        match crate::glass_window::simulate_removal() {
            Ok(()) => log::warn!("simulate-removal: the glass device was removed on purpose"),
            Err(e) => log::warn!("simulate-removal: {e}"),
        }
    }

    /// The machine goes to sleep or wakes up. The time spent asleep is not the warm-up's: the deadlines start over
    /// (`warm_restart`), at the suspend (no timer fires on the way down) and again at the resume.
    pub(super) fn on_power_change(&mut self, resumed: bool) {
        // SAFETY: our own window and timer id.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_WARM_DEADLINE) };
        if !resumed {
            return;
        }
        if let Some(ms) = crate::glass_window::warm_restart(crate::glass_window::warming()) {
            self.warm_slow_seen = false;
            // SAFETY: our own window and timer id; a one-shot, killed when the warm-up ends or fires.
            unsafe { SetTimer(Some(self.hwnd), TIMER_WARM_DEADLINE, ms, None) };
        }
    }
}
