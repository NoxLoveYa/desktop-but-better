//! The event loop's brain: maps [`Event`]s to calls on the [`Guard`], owns the timer deadlines and says what the OS
//! layer must post (docs/taskbar-hide-restore.md 5.4 B, 5.5, 5.6, 6.7). Build step 6. Generic over `Shell`, so it
//! compiles and tests on any OS with a fake shell; it owns no window, hook, handle or OS timer.
//!
//! The OS layer calls [`Reactor::handle`] with the current `now` (`GetTickCount64`) and then:
//! - posts `WM_APP_HIDE_SWEEP` / `WM_APP_AUTOHIDE_CHECK` as [`Effects`] asks,
//! - re-reads the shell pid and the taskbar list when `resync` is set,
//! - arms one OS timer for [`Reactor::next_deadline`].

use crate::events::{Event, TimerKind, Timers};
use crate::os::Shell;
use crate::policy::ReassertTimer;
use crate::reveal::{Foreground, Point, Reveal, Surface};
use crate::supervise::UiWait;
use crate::sweep::{Guard, RestoreReport, RetryOutcome, StateStore, SweepOutcome, SweepReport};
use crate::Result;

/// What the OS layer must do after an event.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Effects {
    /// Post `WM_APP_HIDE_SWEEP` (the policy's `pending` flag was clear: one post per burst).
    pub post_sweep: bool,
    /// Post `WM_APP_AUTOHIDE_CHECK`.
    pub post_check: bool,
    /// The taskbar list or the shell process may have changed: refresh the hook's taskbar list, the hook mode and the
    /// process handle.
    pub resync: bool,
    /// A sweep asked explorer to hide windows: the OS layer stamps the time (it filters out show events that are not
    /// newer, see `events::show_is_stale`).
    pub hid: bool,
    /// The UI showed no bar within [`crate::supervise::UI_READY_TIMEOUT_MS`]: terminate it (the exit goes through the
    /// respawn policy, which respawns or gives up and restores).
    pub kill_ui: bool,
}

pub struct Reactor<S: Shell, T: StateStore> {
    guard: Box<Guard<S, T>>,
    timers: Timers,
    /// A show event came in since the last sweep that ran: explorer showed a window after our last hide, so the next
    /// hide is fight evidence for the breaker (5.6).
    show_seen: bool,
    /// An auto-hide check is owed (posted or about to run): the same pending-flag pattern as the sweep (6.7 step 1).
    check_pending: bool,
    /// "Show the Windows taskbar" (3.6): while it runs, hide sweeps do nothing.
    reveal: Reveal,
    /// The UI has not shown a bar yet (3.7): hide sweeps are paused, the Windows taskbar is the user's taskbar.
    ui_wait: UiWait,
}

impl<S: Shell, T: StateStore> Reactor<S, T> {
    pub fn new(guard: Box<Guard<S, T>>) -> Self {
        Self {
            guard,
            timers: Timers::default(),
            show_seen: false,
            check_pending: false,
            reveal: Reveal::default(),
            ui_wait: UiWait::default(),
        }
    }

    pub fn guard_mut(&mut self) -> &mut Guard<S, T> {
        &mut self.guard
    }

    /// Earliest timer deadline; `None` when idle (no OS timer, no wakeup).
    pub fn next_deadline(&self) -> Option<u64> {
        [
            self.timers.next_deadline(),
            self.reveal.deadline(),
            self.ui_wait.deadline(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// The UI waits for the user's taskbar until it shows a bar (3.7): sweeps are paused.
    pub fn ui_waiting(&self) -> bool {
        self.ui_wait.is_waiting()
    }

    /// A reveal runs: the OS layer listens to foreground changes meanwhile (and only meanwhile).
    pub fn reveal_active(&self) -> bool {
        self.reveal.is_active()
    }

    /// 3.6, `DBB_REVEAL_TASKBAR(1)`: pause hiding and show the taskbar windows. `fg_on_taskbar`: the foreground is on
    /// the taskbar already. The focus goes to the taskbar when its windows are shown (the first show event), or at once
    /// when they were visible already. The auto-hide setting, the state file and the app-bar reservations stay as they
    /// are: explorer's taskbar simply shows on top of our dock while it is revealed.
    pub fn reveal_start(&mut self, now: u64, fg_on_taskbar: bool, point: Option<Point>) -> Effects {
        self.reveal.start(now, fg_on_taskbar, point);
        self.show_seen = false; // the shows that follow are ours, not explorer's
        let all_visible = self.guard.show_taskbars();
        if all_visible {
            self.focus_for_reveal(now);
        }
        log::info!(
            "reveal: Windows taskbar shown, hiding paused (all visible already: {all_visible})"
        );
        Effects::default()
    }

    /// 3.6, `DBB_REVEAL_TASKBAR(0)`: hide again. Nothing happens when no reveal runs.
    pub fn reveal_stop(&mut self) -> Effects {
        let mut fx = Effects::default();
        if self.reveal.stop() {
            log::info!("reveal: ended by request");
            self.end_reveal(&mut fx);
        }
        fx
    }

    /// 3.6: the foreground moved to a window; `surface` says whether it belongs to the taskbar (or is no real change).
    /// Leaving the taskbar (after it had the focus) ends the reveal.
    pub fn foreground_changed(&mut self, now: u64, surface: Surface) -> Effects {
        let mut fx = Effects::default();
        if self.reveal.foreground(now, surface) == Foreground::Leave {
            log::info!("reveal: the foreground left the taskbar");
            self.end_reveal(&mut fx);
        }
        fx
    }

    /// The focus request of the reveal goes out once per start, and at most once per focus interval over all starts.
    fn focus_for_reveal(&mut self, now: u64) {
        if self.reveal.take_focus_request() {
            if self.guard.policy_mut().try_reveal_focus(now) {
                let point = self.reveal.point();
                self.guard.focus_taskbar(point);
            } else {
                log::debug!("reveal: focus request skipped (rate limit)");
            }
        }
    }

    /// The reveal is over (the state is already cleared): hide again with a normal sweep. The shows seen meanwhile were
    /// ours, so the hide is no fight evidence.
    fn end_reveal(&mut self, fx: &mut Effects) {
        self.show_seen = false;
        self.request_sweep(fx);
    }

    /// The first sweep after the guard started (the hook is already in place).
    pub fn start(&mut self) -> Effects {
        let mut fx = Effects {
            resync: true,
            ..Effects::default()
        };
        self.request_sweep(&mut fx);
        fx
    }

    pub fn handle(&mut self, ev: Event, now: u64) -> Effects {
        let mut fx = Effects::default();
        match ev {
            Event::TaskbarCreated => {
                // Explorer restarted: new cache, new shell pid, auto-hide cache unknown (5.4 B). A reveal is over: the
                // taskbar it showed is gone.
                self.reveal.stop();
                self.guard.explorer_restarted();
                self.timers.cancel(TimerKind::Reassert);
                fx.resync = true;
                self.request_sweep(&mut fx);
            }
            Event::ShellExited => {
                self.reveal.stop();
                self.guard.explorer_restarted();
                self.timers.cancel(TimerKind::Reassert);
                fx.resync = true;
            }
            Event::DisplayChange | Event::Rediscover => {
                self.guard.invalidate_taskbars();
                fx.resync = true;
                self.request_sweep(&mut fx);
                // Explorer's new taskbar windows come as a rediscovery, not as a show event: the focus request that is
                // still owed goes out here, if the reveal is young. A later one is no part of our show: drop the request.
                if self.reveal.is_active() {
                    if self.reveal.started_within_resync_window(now) {
                        self.focus_for_reveal(now);
                    } else {
                        self.reveal.drop_focus_request();
                    }
                }
            }
            Event::SettingChange => {
                self.request_check(&mut fx);
                self.request_sweep(&mut fx);
            }
            Event::Resume => {
                // The time asleep is not the UI's start-up time (`GetTickCount64` counts it). The sent power message comes
                // before the OS timer's `WM_TIMER`, so the deadline is moved before it can be checked.
                self.ui_wait.resumed(now);
                self.request_sweep(&mut fx);
            }
            Event::Show if self.reveal.is_active() => self.focus_for_reveal(now),
            // 3.7: nothing is hidden while the UI shows no bar, so a show is nobody's fight with us.
            Event::Show if self.ui_wait.is_waiting() => {}
            Event::Show => {
                self.show_seen = true;
                self.request_sweep(&mut fx);
            }
            Event::Sweep => self.run_sweep(now, &mut fx, false),
            Event::Check => {
                if self.check_pending {
                    self.run_check(now, "posted");
                }
            }
            Event::Timer => self.on_timer(now, &mut fx),
            // The OS layer calls `shutdown` after it unhooked; the watchdog is not the reactor's business.
            Event::Close | Event::WatchdogExited | Event::UiExited => {}
        }
        fx
    }

    /// The UI registered or moved an app bar, or the work area changed (5.6): explorer re-lays out and re-shows the
    /// taskbar for a while; hides inside the grace window hide again but do not count towards the breaker.
    pub fn layout_changed(&mut self, now: u64) {
        self.guard.policy_mut().extend_grace(now);
    }

    /// The UI process (re)started by us: its fight history and back-off level start from zero (5.6).
    ///
    /// Also 3.7: the Windows taskbar stays (is shown again) until the UI says it shows a bar ([`ui_ready`](Self::ui_ready)),
    /// and the UI has [`crate::supervise::UI_READY_TIMEOUT_MS`] to say it.
    pub fn ui_started(&mut self, now: u64) {
        self.guard.policy_mut().reset_fight();
        self.ui_wait.started(now);
        self.show_for_ui_wait();
    }

    /// The UI process is gone (3.7): no dbb bar is on the screen, so the Windows taskbar is shown until the next UI
    /// shows one. Nothing is hidden meanwhile.
    pub fn ui_down(&mut self) {
        self.ui_wait.down();
        self.show_for_ui_wait();
    }

    fn show_for_ui_wait(&mut self) {
        self.show_seen = false; // the shows that follow are ours
        let all_visible = self.guard.show_taskbars();
        log::info!("UI not ready: Windows taskbar kept, hiding paused (all visible already: {all_visible})");
    }

    /// `DBB_UI_READY` from the running UI (3.7): at least one bar is visible, the taskbar may go. The hide sweep it asks
    /// for does everything that is owed (hide, auto-hide write); the shows seen meanwhile were ours, so the hide is no
    /// fight evidence.
    pub fn ui_ready(&mut self) -> Effects {
        let mut fx = Effects::default();
        if self.ui_wait.ready() {
            log::info!("UI ready: hiding the Windows taskbar");
            self.show_seen = false;
            self.request_sweep(&mut fx);
        }
        fx
    }

    /// 5.8: the timers are dropped first, then the guard restores. The OS layer has unhooked already.
    pub fn shutdown(&mut self) -> Result<RestoreReport> {
        self.timers.clear();
        self.reveal.stop(); // the restore shows everything anyway
        self.guard.restore()
    }

    /// A retired guard's retry of an incomplete restore: runs only while the state file is still ours.
    pub fn retry_shutdown(&mut self) -> Result<RetryOutcome> {
        self.guard.retry_restore()
    }

    /// Show the hidden taskbar windows only (no app-bar message, no state file).
    pub fn show_hidden_taskbars(&mut self) -> RestoreReport {
        self.guard.show_hidden_taskbars()
    }

    fn request_sweep(&mut self, fx: &mut Effects) {
        if self.guard.policy_mut().request_sweep() {
            fx.post_sweep = true;
        }
    }

    fn request_check(&mut self, fx: &mut Effects) {
        if !self.check_pending {
            self.check_pending = true;
            fx.post_check = true;
        }
    }

    fn run_check(&mut self, now: u64, cause: &str) {
        self.check_pending = false;
        match self.guard.check_autohide(now) {
            Ok(Some(obs)) => {
                log::debug!("auto-hide check ({cause}): {obs:?}");
                self.apply_reassert(obs.timer, now);
            }
            Ok(None) => log::debug!("auto-hide check ({cause}): skipped"),
            Err(e) => log::error!("auto-hide check ({cause}): state file write failed: {e}"),
        }
    }

    fn apply_reassert(&mut self, t: ReassertTimer, now: u64) {
        match t {
            ReassertTimer::Arm(ms) => self.timers.arm(TimerKind::Reassert, now, ms),
            ReassertTimer::Cancel => self.timers.cancel(TimerKind::Reassert),
            ReassertTimer::Unchanged => {}
        }
    }

    /// `from_settle`: the sweep is the one a settle timer asked for, so a hide in it is a "re-show without event"
    /// (5.5, build step 8 decides from these lines whether the settle check stays).
    fn run_sweep(&mut self, now: u64, fx: &mut Effects, from_settle: bool) {
        if self.reveal.is_active() || self.ui_wait.is_waiting() {
            // 3.6, 3.7: hiding is paused. The sweep the end of the reveal (or the UI's `DBB_UI_READY`) asks for does
            // everything that is owed (hide, auto-hide write), so nothing is kept from this one but the "post again"
            // permission.
            self.guard.policy_mut().cancel_pending();
            log::debug!(
                "sweep skipped: the Windows taskbar is revealed or the UI shows no bar yet"
            );
            return;
        }
        // Evidence that explorer showed a window after our last hide: a show event, or the settle check finding one.
        // Other triggers (a setting broadcast, a resume) can run while a hide is still queued in a busy explorer.
        let evidence = self.show_seen || from_settle;
        let report: SweepReport = self.guard.hide_sweep_as(now, evidence);
        log::debug!(
            "sweep: hid {}, evidence {evidence}, {:?}",
            report.hid,
            report.outcome
        );
        if matches!(report.outcome, SweepOutcome::Ran | SweepOutcome::NoTaskbars) {
            self.show_seen = false;
        }
        fx.hid |= report.hid > 0;
        if from_settle && report.hid > 0 {
            log::info!(
                "re-show without event: settle check hid {} taskbar window(s)",
                report.hid
            );
        }
        if let Some(ms) = report.settle_ms {
            self.timers.arm(TimerKind::Settle, now, ms);
        }
        if let Some(ms) = report.write_retry_ms {
            self.timers.arm(TimerKind::WriteRetry, now, ms);
        }
        if let SweepOutcome::BackOff {
            arm_timer_ms: Some(ms),
        } = report.outcome
        {
            self.timers.arm(TimerKind::Backoff, now, ms);
        }
        if let Some(t) = report.reassert {
            self.apply_reassert(t, now);
        }
        if report.rerun {
            self.request_sweep(fx);
        }
        fx.resync = true; // the sweep may have rebuilt the taskbar list
    }

    /// WM_TIMER (5.5): every kind that is due does its work. Timer-driven sweeps run inline: `WM_TIMER` is delivered
    /// only when the queue holds nothing else, so a posted sweep could not be ahead of this one.
    fn on_timer(&mut self, now: u64, fx: &mut Effects) {
        if self.reveal.expire(now) {
            log::info!("reveal: the taskbar never got the focus; ending after the timeout");
            self.end_reveal(fx);
        }
        if self.ui_wait.expire(now) {
            log::error!(
                "the UI showed no bar within {} ms; terminating it",
                crate::supervise::UI_READY_TIMEOUT_MS
            );
            fx.kill_ui = true;
        }
        if self.reveal.recheck_due(now) {
            // The foreground was a hidden, cloaked or gone window: it may be visible by now without a new event.
            let surface = self.guard.shell_mut().foreground_surface();
            if self.reveal.recheck(now, surface) == Foreground::Leave {
                log::info!(
                    "reveal: the foreground is not the taskbar any more ({surface:?}); ending"
                );
                self.end_reveal(fx);
            }
        }
        let due = self.timers.take_due(now);
        let mut sweep = false;
        let mut from_settle = false;
        if due.has(TimerKind::Settle) {
            if let Some(next) = self.guard.policy_mut().on_settle_timer() {
                self.timers.arm(TimerKind::Settle, now, next);
            }
            if self.guard.confirm_pending() {
                self.run_check(now, "confirm");
            }
            sweep = true;
            from_settle = true;
        }
        if due.has(TimerKind::Reassert) {
            self.run_check(now, "re-assert delay");
            sweep = true;
        }
        if due.has(TimerKind::Backoff) || due.has(TimerKind::WriteRetry) {
            sweep = true;
        }
        if sweep {
            self.run_sweep(now, fx, from_settle);
        }
    }
}

#[cfg(test)]
mod tests;
