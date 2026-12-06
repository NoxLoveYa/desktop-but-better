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
mod tests {
    use super::*;
    use crate::os::Taskbar;
    use crate::policy::Timings;
    use crate::state::{self, StateFile};
    use crate::sweep::{Identity, Started};
    use crate::Error;
    use std::cell::RefCell;
    use std::rc::Rc;

    struct World {
        visible: Vec<bool>,
        autohide: bool,
        ignore_set: bool,
        invalidations: u32,
        get_states: u32,
        sets: u32,
        file: Option<String>,
        /// Explorer is slow: a hide stays queued (window still visible) until `flush`.
        lag: bool,
        queued: Vec<usize>,
        /// `focus_taskbar` calls.
        focused: u32,
        /// The monitor point of each `focus_taskbar` call.
        focus_points: Vec<Option<Point>>,
        /// What `foreground_surface` reads.
        fg: Surface,
    }

    type W = Rc<RefCell<World>>;

    /// Explorer works through the queued hides.
    fn flush(w: &W) {
        let mut w = w.borrow_mut();
        for i in std::mem::take(&mut w.queued) {
            w.visible[i] = false;
        }
    }

    struct FakeShell {
        w: W,
        cache: Vec<Taskbar>,
    }

    impl Shell for FakeShell {
        fn taskbars(&mut self) -> &[Taskbar] {
            let n = self.w.borrow().visible.len();
            self.cache = (0..n)
                .map(|i| Taskbar {
                    hwnd: 0x100 + i as isize,
                    is_primary: i == 0,
                })
                .collect();
            &self.cache
        }
        fn invalidate(&mut self) {
            self.w.borrow_mut().invalidations += 1;
        }
        fn is_visible(&self, t: &Taskbar) -> bool {
            self.w.borrow().visible[(t.hwnd - 0x100) as usize]
        }
        fn is_hung(&self, _t: &Taskbar) -> bool {
            false
        }
        fn autohide(&self) -> Option<bool> {
            let mut w = self.w.borrow_mut();
            w.get_states += 1;
            Some(w.autohide)
        }
        fn set_autohide(&self, on: bool) -> Result<()> {
            let mut w = self.w.borrow_mut();
            w.sets += 1;
            if !w.ignore_set {
                w.autohide = on;
            }
            Ok(())
        }
        fn hide_async(&self, t: &Taskbar) -> Result<()> {
            let mut w = self.w.borrow_mut();
            let i = (t.hwnd - 0x100) as usize;
            if w.lag {
                w.queued.push(i);
            } else {
                w.visible[i] = false;
            }
            Ok(())
        }
        fn show_async(&self, t: &Taskbar) -> Result<()> {
            self.w.borrow_mut().visible[(t.hwnd - 0x100) as usize] = true;
            Ok(())
        }
        fn taskbar_is_foreground(&self) -> bool {
            false
        }
        fn move_focus_to_desktop(&self) -> Result<()> {
            Ok(())
        }
        fn focus_taskbar(&self, point: Option<Point>) -> Result<()> {
            let mut w = self.w.borrow_mut();
            w.focused += 1;
            w.focus_points.push(point);
            Ok(())
        }
        fn foreground_surface(&self) -> Surface {
            self.w.borrow().fg
        }
    }

    struct FakeStore(W);

    impl StateStore for FakeStore {
        fn read(&self) -> Result<Option<String>> {
            Ok(self.0.borrow().file.clone())
        }
        fn write(&self, s: &StateFile) -> Result<()> {
            self.0.borrow_mut().file = Some(state::serialize(s));
            Ok(())
        }
        fn delete(&self) -> Result<()> {
            self.0.borrow_mut().file = None;
            Ok(())
        }
    }

    fn world(autohide: bool, taskbars: usize) -> W {
        Rc::new(RefCell::new(World {
            visible: vec![true; taskbars],
            autohide,
            ignore_set: false,
            invalidations: 0,
            get_states: 0,
            sets: 0,
            file: None,
            lag: false,
            queued: vec![],
            focused: 0,
            focus_points: Vec::new(),
            fg: Surface::Ignored,
        }))
    }

    fn reactor(w: &W) -> Reactor<FakeShell, FakeStore> {
        let shell = FakeShell {
            w: w.clone(),
            cache: vec![],
        };
        let started = Guard::start(
            shell,
            FakeStore(w.clone()),
            Timings::default(),
            Identity { pid: 1, created: 2 },
            |_| None,
        );
        match started {
            Ok(Started::Guard(g)) => Reactor::new(g),
            _ => panic!("expected a guard"),
        }
    }

    fn all_hidden(w: &W) -> bool {
        w.borrow().visible.iter().all(|v| !v)
    }

    #[test]
    fn start_requests_one_sweep_and_a_resync() {
        let w = world(true, 2);
        let mut r = reactor(&w);
        assert_eq!(
            r.start(),
            Effects {
                post_sweep: true,
                post_check: false,
                resync: true,
                hid: false,
                kill_ui: false
            }
        );
        assert_eq!(r.next_deadline(), None);
    }

    #[test]
    fn a_burst_of_triggers_is_one_post_each() {
        let w = world(true, 1);
        let mut r = reactor(&w);
        let first = r.handle(Event::SettingChange, 0);
        assert!(first.post_sweep && first.post_check);
        for ev in [
            Event::SettingChange,
            Event::Show,
            Event::Resume,
            Event::SettingChange,
        ] {
            let fx = r.handle(ev, 1);
            assert!(!fx.post_sweep && !fx.post_check, "{ev:?}");
        }
        // The posted sweep runs; the next trigger posts again.
        r.handle(Event::Sweep, 2);
        assert!(r.handle(Event::Show, 3).post_sweep);
    }

    #[test]
    fn the_posted_check_runs_once_and_reads_the_state_once() {
        let w = world(true, 1);
        let mut r = reactor(&w);
        let reads = w.borrow().get_states;
        r.handle(Event::SettingChange, 0);
        r.handle(Event::Check, 1);
        r.handle(Event::Check, 2); // nothing owed any more
        assert_eq!(w.borrow().get_states, reads + 1);
        assert!(r.handle(Event::SettingChange, 3).post_check);
    }

    #[test]
    fn sweep_hides_and_the_settle_schedule_is_300_then_2000_then_idle() {
        let w = world(true, 2);
        let mut r = reactor(&w);
        r.start();
        let fx = r.handle(Event::Sweep, 1000);
        assert!(all_hidden(&w) && fx.resync);
        assert_eq!(r.next_deadline(), Some(1300));
        // First settle: nothing visible, nothing to hide; the next one is armed.
        r.handle(Event::Timer, 1300);
        assert_eq!(r.next_deadline(), Some(3300));
        r.handle(Event::Timer, 3300);
        assert_eq!(r.next_deadline(), None); // idle: no OS timer
        assert!(all_hidden(&w));
    }

    #[test]
    fn settle_check_catches_a_reshow_without_event() {
        let w = world(true, 1);
        let mut r = reactor(&w);
        r.start();
        r.handle(Event::Sweep, 1000);
        w.borrow_mut().visible[0] = true; // explorer re-showed it and no event reached us
        r.handle(Event::Timer, 1300);
        assert!(all_hidden(&w));
        assert_eq!(r.next_deadline(), Some(1300 + 300)); // the hide restarted the schedule
    }

    #[test]
    fn first_settle_runs_the_confirm_check_after_our_write() {
        let w = world(false, 1);
        let mut r = reactor(&w);
        r.start();
        r.handle(Event::Sweep, 1000);
        assert_eq!(w.borrow().sets, 1);
        assert!(r.guard_mut().confirm_pending());
        let reads = w.borrow().get_states;
        r.handle(Event::Timer, 1300);
        assert_eq!(w.borrow().get_states, reads + 1); // the confirm check
        assert!(!r.guard_mut().confirm_pending());
        r.handle(Event::Timer, 3300);
        assert_eq!(w.borrow().get_states, reads + 1); // only the first settle checks
    }

    #[test]
    fn rate_limited_write_arms_the_retry_timer() {
        let w = world(false, 1);
        w.borrow_mut().ignore_set = true; // a policy blocks our write
        let mut r = reactor(&w);
        r.start();
        r.handle(Event::Sweep, 1000); // write 1
        r.handle(Event::Timer, 1300); // confirm reads off; the sweep is rate limited
        assert!(r.timers.is_armed(TimerKind::WriteRetry));
        let sets = w.borrow().sets;
        r.handle(Event::Timer, 1300 + 1700 + 20); // retry deadline passed: write 2 goes out
        assert_eq!(w.borrow().sets, sets + 1);
    }

    #[test]
    fn fight_breaker_arms_one_backoff_timer_and_the_expiry_sweeps() {
        let w = world(true, 1);
        let mut r = reactor(&w);
        r.start();
        let mut t = 1000;
        for _ in 0..9 {
            w.borrow_mut().visible[0] = true;
            r.handle(Event::Show, t); // explorer shows it again, every time
            r.handle(Event::Sweep, t);
            t += 10;
        }
        // In back-off: a show event posts a sweep; the sweep does not hide and arms the back-off timer.
        w.borrow_mut().visible[0] = true;
        r.handle(Event::Show, t);
        r.handle(Event::Sweep, t);
        assert!(w.borrow().visible[0], "not hidden during back-off");
        assert!(r.timers.is_armed(TimerKind::Backoff));
        // Expiry: the sweep runs and hides.
        r.handle(Event::Timer, t + 300);
        assert!(all_hidden(&w));
    }

    /// Start-up on the owner's PC: the first sweep waits in `ABM_SETSTATE` while explorer applies it, so its hides stay
    /// queued; the setting broadcast of our own write sweeps again and finds the windows still visible. Then explorer
    /// shows the taskbar 7 times while it settles. That is 9 hiding sweeps in one second, but only 7 are evidence of
    /// explorer showing again; the other two repeat a hide that is still queued.
    #[test]
    fn queued_hides_are_not_fight_evidence() {
        let w = world(false, 2);
        w.borrow_mut().lag = true;
        let mut r = reactor(&w);
        r.start();
        let fx = r.handle(Event::Sweep, 1000);
        assert!(fx.hid && w.borrow().sets == 1);
        // Our own write broadcasts a setting change; explorer has not processed the hide yet.
        r.handle(Event::SettingChange, 1010);
        r.handle(Event::Sweep, 1010);
        assert_eq!(w.borrow().queued.len(), 4, "the queued hide is asked again");
        flush(&w);
        let mut t = 1100;
        for i in 0..7 {
            w.borrow_mut().visible[0] = true; // explorer's own re-show
            r.handle(Event::Show, t);
            r.handle(Event::Sweep, t);
            flush(&w);
            assert!(!r.guard_mut().policy_mut().in_backoff(t), "show {i}");
            t += 40;
        }
        assert!(all_hidden(&w));
        assert!(!r.timers.is_armed(TimerKind::Backoff));
    }

    /// Explorer re-shows the taskbar 5 to 7 times right after our ABM_SETSTATE (5.6): inside the grace window these
    /// hide again but never count, even when there are more than the breaker allows.
    #[test]
    fn reshow_burst_after_our_write_never_backs_off() {
        let w = world(false, 1);
        let mut r = reactor(&w);
        r.start();
        r.handle(Event::Sweep, 1000); // the write; the grace window is 1000..1300 (the fake write takes no time)
        assert_eq!(w.borrow().sets, 1);
        for i in 0..12u64 {
            let t = 1005 + i * 20;
            w.borrow_mut().visible[0] = true;
            r.handle(Event::Show, t);
            r.handle(Event::Sweep, t);
            assert!(
                all_hidden(&w) && !r.guard_mut().policy_mut().in_backoff(t),
                "show {i}"
            );
        }
        assert!(!r.timers.is_armed(TimerKind::Backoff));
        // The first sweep after the window reports the absorbed count (once).
        assert_eq!(r.guard_mut().policy_mut().take_absorbed(1245), None);
        assert_eq!(r.guard_mut().policy_mut().take_absorbed(1300), Some(12));
    }

    /// A loop that goes on after the window is a real fight: the breaker trips as before.
    #[test]
    fn a_loop_continuing_after_the_grace_window_still_trips_the_breaker() {
        let w = world(false, 1);
        let mut r = reactor(&w);
        r.start();
        r.handle(Event::Sweep, 1000);
        let mut t = 1005;
        for _ in 0..12 {
            w.borrow_mut().visible[0] = true;
            r.handle(Event::Show, t);
            r.handle(Event::Sweep, t);
            t += 20;
        }
        t = 1400; // the window ended at 1300
        let mut tripped = false;
        for _ in 0..9 {
            w.borrow_mut().visible[0] = true;
            r.handle(Event::Show, t);
            r.handle(Event::Sweep, t);
            tripped |= r.guard_mut().policy_mut().in_backoff(t);
            t += 10;
        }
        assert!(tripped, "9 counted hides in a second enter back-off");
    }

    /// The UI's app-bar calls (ABM_NEW / QUERYPOS / SETPOS on each monitor) make explorer re-show its taskbar many times
    /// with no write of ours before: inside the layout grace window these never back off, and each work-area change
    /// pushes the window on.
    #[test]
    fn app_bar_layout_burst_never_backs_off() {
        let w = world(true, 1);
        let mut r = reactor(&w);
        r.start();
        r.handle(Event::Sweep, 1000);
        let mut t = 2000;
        for i in 0..40u64 {
            if i % 8 == 0 {
                r.layout_changed(t); // an ABM_* call or SPI_SETWORKAREA
            }
            w.borrow_mut().visible[0] = true;
            r.handle(Event::Show, t);
            r.handle(Event::Sweep, t);
            assert!(
                all_hidden(&w) && !r.guard_mut().policy_mut().in_backoff(t),
                "show {i}"
            );
            t += 100; // 10 hides a second: more than the breaker allows, over 4 s
        }
        assert!(!r.timers.is_armed(TimerKind::Backoff));
    }

    /// A loop that goes on after the layout window is a real fight: the breaker trips as before.
    #[test]
    fn a_loop_after_the_layout_window_still_trips_the_breaker() {
        let w = world(true, 1);
        let mut r = reactor(&w);
        r.start();
        r.layout_changed(1000); // window until 2500
        let mut t = 2500;
        let mut tripped = false;
        for _ in 0..9 {
            w.borrow_mut().visible[0] = true;
            r.handle(Event::Show, t);
            r.handle(Event::Sweep, t);
            tripped |= r.guard_mut().policy_mut().in_backoff(t);
            t += 10;
        }
        assert!(tripped);
    }

    /// A respawned UI does not inherit the back-off of the process before it.
    #[test]
    fn ui_start_resets_the_back_off() {
        let w = world(true, 1);
        let mut r = reactor(&w);
        r.start();
        let mut t = 1000;
        for _ in 0..9 {
            w.borrow_mut().visible[0] = true;
            r.handle(Event::Show, t);
            r.handle(Event::Sweep, t);
            t += 10;
        }
        assert!(r.guard_mut().policy_mut().in_backoff(t));
        assert_eq!(r.guard_mut().policy_mut().backoff_level(), 1);
        r.ui_started(t);
        assert!(!r.guard_mut().policy_mut().in_backoff(t));
        assert_eq!(r.guard_mut().policy_mut().backoff_level(), 0);
        r.ui_ready();
        w.borrow_mut().visible[0] = true;
        r.handle(Event::Show, t);
        r.handle(Event::Sweep, t);
        assert!(all_hidden(&w), "sweeps run again at once");
    }

    #[test]
    fn hides_without_a_show_event_never_enter_back_off() {
        let w = world(true, 1);
        let mut r = reactor(&w);
        r.start();
        for t in 0..20u64 {
            w.borrow_mut().visible[0] = true;
            r.handle(Event::Resume, t);
            r.handle(Event::Sweep, t);
            assert!(all_hidden(&w) && !r.guard_mut().policy_mut().in_backoff(t));
        }
        assert!(r.timers.is_armed(TimerKind::Settle)); // the settle check still follows each hide
    }

    #[test]
    fn adopted_change_to_off_arms_reassert_then_the_check_and_write_follow() {
        let w = world(true, 1);
        let mut r = reactor(&w);
        r.start();
        r.handle(Event::Sweep, 1000);
        w.borrow_mut().autohide = false; // the user turns it off in Settings
        let fx = r.handle(Event::SettingChange, 5000);
        assert!(fx.post_check);
        r.handle(Event::Check, 5001);
        assert!(!r.guard_mut().restore_autohide());
        assert!(
            !state::parse(w.borrow().file.as_deref().unwrap())
                .unwrap()
                .restore_autohide
        );
        assert!(r.timers.is_armed(TimerKind::Reassert));
        let sets = w.borrow().sets;
        r.handle(Event::Sweep, 5002); // inside the delay: no write
        assert_eq!(w.borrow().sets, sets);
        // 3 s later: check, sweep, write.
        w.borrow_mut().visible[0] = true;
        r.handle(Event::Timer, 8100);
        assert_eq!(w.borrow().sets, sets + 1);
        assert!(w.borrow().autohide);
    }

    #[test]
    fn adopted_change_to_on_cancels_reassert() {
        let w = world(true, 1);
        let mut r = reactor(&w);
        r.start();
        w.borrow_mut().autohide = false;
        r.handle(Event::SettingChange, 5000);
        r.handle(Event::Check, 5000);
        assert!(r.timers.is_armed(TimerKind::Reassert));
        w.borrow_mut().autohide = true; // within 3 s: on again
        r.handle(Event::SettingChange, 6000);
        r.handle(Event::Check, 6000);
        assert!(!r.timers.is_armed(TimerKind::Reassert));
        assert!(r.guard_mut().restore_autohide());
    }

    #[test]
    fn taskbar_created_resets_the_cache_cancels_reassert_and_sweeps() {
        let w = world(true, 1);
        let mut r = reactor(&w);
        r.start();
        w.borrow_mut().autohide = false;
        r.handle(Event::SettingChange, 5000);
        r.handle(Event::Check, 5000);
        assert!(r.timers.is_armed(TimerKind::Reassert));
        r.handle(Event::Sweep, 5001); // the sweep the setting change posted
        let inv = w.borrow().invalidations;
        let fx = r.handle(Event::TaskbarCreated, 6000);
        assert!(fx.resync && fx.post_sweep);
        assert!(w.borrow().invalidations > inv);
        assert!(!r.timers.is_armed(TimerKind::Reassert));
        assert_eq!(r.guard_mut().tracker().cached(), None);
        // The next sweep runs the check inline first (cache unknown), then hides.
        let reads = w.borrow().get_states;
        r.handle(Event::Sweep, 6001);
        assert_eq!(w.borrow().get_states, reads + 1, "inline check");
        assert!(all_hidden(&w));
    }

    #[test]
    fn display_change_and_new_window_rebuild_the_taskbar_list() {
        let w = world(true, 1);
        let mut r = reactor(&w);
        for ev in [Event::DisplayChange, Event::Rediscover] {
            let inv = w.borrow().invalidations;
            let fx = r.handle(ev, 0);
            assert!(fx.resync, "{ev:?}");
            assert_eq!(w.borrow().invalidations, inv + 1, "{ev:?}");
            r.handle(Event::Sweep, 1); // consume the pending sweep
        }
        // A plain show event does not rebuild.
        let inv = w.borrow().invalidations;
        assert!(!r.handle(Event::Show, 2).resync);
        assert_eq!(w.borrow().invalidations, inv);
    }

    #[test]
    fn shell_exit_forgets_the_auto_hide_cache_and_asks_for_a_resync() {
        let w = world(true, 1);
        let mut r = reactor(&w);
        let fx = r.handle(Event::ShellExited, 0);
        assert!(fx.resync && !fx.post_sweep);
        assert_eq!(r.guard_mut().tracker().cached(), None);
    }

    #[test]
    fn shutdown_clears_the_timers_and_restores() {
        let w = world(false, 2);
        let mut r = reactor(&w);
        r.start();
        r.handle(Event::Sweep, 1000);
        assert!(r.next_deadline().is_some() && w.borrow().autohide && all_hidden(&w));
        let report = r.shutdown().unwrap();
        assert!(report.complete());
        assert_eq!(r.next_deadline(), None);
        assert!(!w.borrow().autohide);
        assert!(w.borrow().visible.iter().all(|v| *v));
        assert!(w.borrow().file.is_none());
    }

    #[test]
    fn incomplete_restore_is_an_error_and_keeps_the_file() {
        let w = world(false, 1);
        let mut r = reactor(&w);
        r.start();
        r.handle(Event::Sweep, 1000);
        w.borrow_mut().visible.clear(); // explorer is gone
        assert!(matches!(r.shutdown(), Err(Error::Incomplete(_))));
        assert!(w.borrow().file.is_some());
    }

    /// A guard that hid the taskbar (auto-hide on, windows hidden), 3.6 tests start from here.
    fn hidden_guard(w: &W) -> Reactor<FakeShell, FakeStore> {
        let mut r = reactor(w);
        r.start();
        r.handle(Event::Sweep, 1000);
        r.handle(Event::Timer, 1300);
        r.handle(Event::Timer, 3300);
        assert!(all_hidden(w) && r.next_deadline().is_none());
        r
    }

    #[test]
    fn reveal_shows_the_taskbars_and_the_sweeps_leave_them_alone() {
        let w = world(true, 2);
        let mut r = hidden_guard(&w);
        let fx = r.reveal_start(5_000, false, None);
        assert_eq!(fx, Effects::default());
        assert!(
            w.borrow().visible.iter().all(|v| *v),
            "SW_SHOWNA on every taskbar"
        );
        assert!(r.reveal_active());
        // Explorer's show events, a setting broadcast and a display change all ask for sweeps: none hides.
        for ev in [
            Event::Show,
            Event::SettingChange,
            Event::DisplayChange,
            Event::Sweep,
            Event::Sweep,
        ] {
            r.handle(ev, 5_100);
        }
        r.handle(Event::Sweep, 5_200);
        assert!(w.borrow().visible.iter().all(|v| *v), "hiding is paused");
        // The paused sweep gave the "post again" permission back.
        assert!(r.handle(Event::SettingChange, 5_300).post_sweep);
    }

    #[test]
    fn reveal_changes_neither_the_auto_hide_setting_nor_the_state_file() {
        let w = world(false, 1);
        let mut r = reactor(&w);
        r.start();
        r.handle(Event::Sweep, 1000); // writes auto-hide on once
        r.handle(Event::Timer, 1300);
        r.handle(Event::Timer, 3300);
        let (sets, file) = (w.borrow().sets, w.borrow().file.clone());
        r.reveal_start(5_000, false, None);
        r.handle(Event::SettingChange, 5_100);
        r.handle(Event::Check, 5_100);
        r.handle(Event::Sweep, 5_100);
        r.foreground_changed(5_150, Surface::Taskbar);
        r.foreground_changed(5_200, Surface::Other);
        assert_eq!(w.borrow().sets, sets, "no ABM_SETSTATE");
        assert_eq!(
            w.borrow().file,
            file,
            "the state file keeps the original value"
        );
    }

    #[test]
    fn the_focus_goes_to_the_taskbar_on_its_first_show_event_once() {
        let w = world(true, 1);
        let mut r = hidden_guard(&w);
        r.reveal_start(5_000, false, None);
        assert_eq!(
            w.borrow().focused,
            0,
            "the windows were hidden: wait until explorer has shown them"
        );
        r.handle(Event::Show, 5_010);
        r.handle(Event::Show, 5_020);
        assert_eq!(w.borrow().focused, 1);
    }

    #[test]
    fn the_focus_goes_at_once_when_the_taskbars_are_visible_already() {
        let w = world(false, 1); // a guard that has not hidden anything yet
        let mut r = reactor(&w);
        r.reveal_start(0, false, None);
        assert_eq!(w.borrow().focused, 1);
        r.handle(Event::Show, 10);
        assert_eq!(w.borrow().focused, 1);
    }

    #[test]
    fn the_focus_request_goes_to_the_monitor_of_the_request() {
        let w = world(false, 2);
        let mut r = reactor(&w);
        r.reveal_start(0, false, Some((2_500, 300)));
        assert_eq!(w.borrow().focus_points, [Some((2_500, 300))]);
        r.reveal_start(2_000, false, None);
        assert_eq!(w.borrow().focus_points, [Some((2_500, 300)), None]);
    }

    #[test]
    fn repeated_reveal_starts_cannot_take_the_focus_in_a_loop() {
        let w = world(false, 1);
        let mut r = reactor(&w);
        r.reveal_start(0, false, None);
        r.reveal_start(300, false, None);
        r.reveal_start(999, false, None);
        assert_eq!(w.borrow().focused, 1, "one request per focus interval");
        r.reveal_start(1_000, false, None);
        assert_eq!(w.borrow().focused, 2);
        // The skipped request is gone, not postponed: a show event later does not take the focus either.
        r.reveal_start(1_200, false, None);
        r.handle(Event::Show, 1_300);
        assert_eq!(w.borrow().focused, 2);
    }

    #[test]
    fn a_rediscovery_or_display_change_sends_the_focus_request_that_is_still_owed() {
        for ev in [Event::Rediscover, Event::DisplayChange] {
            let w = world(true, 1);
            let mut r = hidden_guard(&w);
            r.reveal_start(5_000, false, None);
            assert_eq!(
                w.borrow().focused,
                0,
                "{ev:?}: the taskbar is not shown yet"
            );
            r.handle(ev, 5_020);
            assert_eq!(w.borrow().focused, 1, "{ev:?}");
            r.handle(ev, 5_030);
            r.handle(Event::Show, 5_040);
            assert_eq!(w.borrow().focused, 1, "{ev:?}: once");
        }
        // Without a reveal nothing is focused.
        let w = world(true, 1);
        let mut r = hidden_guard(&w);
        r.handle(Event::Rediscover, 5_000);
        assert_eq!(w.borrow().focused, 0);
    }

    #[test]
    fn a_late_rediscovery_drops_the_owed_focus_request_instead_of_sending_it() {
        use crate::reveal::RESYNC_FOCUS_MS;
        for ev in [Event::Rediscover, Event::DisplayChange] {
            let w = world(true, 1);
            let mut r = hidden_guard(&w);
            r.reveal_start(5_000, false, None);
            // A display change a few seconds later is not part of our show: no focus, and the request is gone.
            r.handle(ev, 5_000 + RESYNC_FOCUS_MS + 1);
            assert_eq!(w.borrow().focused, 0, "{ev:?}");
            r.handle(Event::Show, 5_000 + RESYNC_FOCUS_MS + 2);
            assert_eq!(w.borrow().focused, 0, "{ev:?}: dropped, not postponed");
            assert!(r.reveal_active(), "{ev:?}: the reveal itself goes on");
        }
        let w = world(true, 1);
        let mut r = hidden_guard(&w);
        r.reveal_start(5_000, false, None);
        r.handle(Event::Rediscover, 5_000 + crate::reveal::RESYNC_FOCUS_MS);
        assert_eq!(
            w.borrow().focused,
            1,
            "exactly at the bound the request still goes out"
        );
    }

    #[test]
    fn an_ignored_foreground_is_read_again_and_a_real_one_ends_the_reveal() {
        let w = world(true, 1);
        let mut r = hidden_guard(&w);
        r.reveal_start(5_000, false, None);
        r.foreground_changed(5_010, Surface::Taskbar);
        assert_eq!(r.next_deadline(), None);
        // A launcher gives a hidden window the foreground, then shows it without a new foreground event.
        r.foreground_changed(6_000, Surface::Ignored);
        assert_eq!(r.next_deadline(), Some(6_000 + crate::reveal::RECHECK_MS));
        // Not due yet: nothing is read.
        assert!(!r.handle(Event::Timer, 6_500).post_sweep && r.reveal_active());
        // Due, the window is still hidden: re-armed.
        r.handle(Event::Timer, 7_000);
        assert!(r.reveal_active());
        assert_eq!(r.next_deadline(), Some(8_000));
        // Now it is visible: an app window. The reveal ends with a sweep.
        w.borrow_mut().fg = Surface::Other;
        let fx = r.handle(Event::Timer, 8_000);
        assert!(fx.post_sweep && !r.reveal_active());
        assert_eq!(r.next_deadline(), None);
    }

    #[test]
    fn an_ignored_foreground_that_goes_back_to_the_taskbar_keeps_the_reveal_and_stops_the_timer() {
        let w = world(true, 1);
        let mut r = hidden_guard(&w);
        r.reveal_start(5_000, true, None);
        r.foreground_changed(5_100, Surface::Ignored);
        assert!(r.next_deadline().is_some());
        w.borrow_mut().fg = Surface::Taskbar;
        let fx = r.handle(Event::Timer, 6_100);
        assert!(!fx.post_sweep && r.reveal_active());
        assert_eq!(
            r.next_deadline(),
            None,
            "no timer while the taskbar has the focus"
        );
    }

    #[test]
    fn an_ignored_foreground_that_never_shows_ends_the_reveal_at_the_bound() {
        let w = world(true, 1);
        let mut r = hidden_guard(&w);
        r.reveal_start(5_000, true, None);
        r.foreground_changed(5_000, Surface::Ignored); // the window stays hidden: fg stays Ignored
        let mut t;
        loop {
            t = r
                .next_deadline()
                .expect("a re-check is armed while the reveal runs");
            let fx = r.handle(Event::Timer, t);
            if !r.reveal_active() {
                assert!(fx.post_sweep);
                break;
            }
            assert!(t < 5_000 + crate::reveal::REVEAL_TIMEOUT_MS, "bounded");
        }
        assert_eq!(t, 5_000 + crate::reveal::REVEAL_TIMEOUT_MS);
        assert_eq!(r.next_deadline(), None);
    }

    #[test]
    fn a_late_foreground_of_another_window_drops_the_focus_request() {
        let w = world(true, 1);
        let mut r = hidden_guard(&w);
        r.reveal_start(5_000, false, None);
        // An app took the focus 300 ms after the click: the taskbar's show event must not steal it back.
        r.foreground_changed(5_300, Surface::Other);
        r.handle(Event::Show, 5_310);
        assert_eq!(w.borrow().focused, 0);
        assert!(r.reveal_active(), "the timeout still ends the reveal");
        // The closing menu giving the focus back right away does not.
        let w = world(true, 1);
        let mut r = hidden_guard(&w);
        r.reveal_start(5_000, false, None);
        r.foreground_changed(5_050, Surface::Other);
        r.handle(Event::Show, 5_060);
        assert_eq!(w.borrow().focused, 1);
    }

    #[test]
    fn the_foreground_leaving_the_taskbar_hides_again_with_a_sweep() {
        let w = world(true, 2);
        let mut r = hidden_guard(&w);
        r.reveal_start(5_000, false, None);
        // The closing menu gives the focus back to the app first: still revealed.
        assert_eq!(
            r.foreground_changed(5_010, Surface::Other),
            Effects::default()
        );
        assert!(r.reveal_active());
        // The taskbar, then its flyout, keep it; so does a hidden window (an app before its tray menu).
        assert_eq!(
            r.foreground_changed(5_020, Surface::Taskbar),
            Effects::default()
        );
        assert_eq!(
            r.foreground_changed(5_030, Surface::Taskbar),
            Effects::default()
        );
        assert_eq!(
            r.foreground_changed(5_040, Surface::Ignored),
            Effects::default()
        );
        assert!(r.reveal_active());
        // An app takes the focus: the reveal ends and one sweep is posted.
        let fx = r.foreground_changed(5_050, Surface::Other);
        assert!(fx.post_sweep && !r.reveal_active());
        r.handle(Event::Sweep, 9_000);
        assert!(all_hidden(&w));
    }

    #[test]
    fn the_hide_after_a_reveal_is_no_fight_evidence() {
        let w = world(true, 1);
        let mut r = hidden_guard(&w);
        // Many shows during the reveal (ours, and explorer's slide-in) must not push the breaker towards back-off.
        for round in 0..6u64 {
            r.reveal_start(5_000 + round * 1_000, false, None);
            for _ in 0..4 {
                r.handle(Event::Show, 5_000 + round * 1_000 + 1);
            }
            r.foreground_changed(5_000 + round * 1_000 + 2, Surface::Taskbar);
            r.foreground_changed(5_000 + round * 1_000 + 3, Surface::Other);
            r.handle(Event::Sweep, 5_500 + round * 1_000);
            assert!(all_hidden(&w), "round {round}");
        }
        assert!(!r.timers.is_armed(TimerKind::Backoff));
    }

    #[test]
    fn the_timeout_ends_a_reveal_the_taskbar_never_got_the_focus_in() {
        let w = world(true, 1);
        let mut r = hidden_guard(&w);
        r.reveal_start(5_000, false, None);
        assert_eq!(
            r.next_deadline(),
            Some(5_000 + crate::reveal::REVEAL_TIMEOUT_MS)
        );
        let fx = r.handle(Event::Timer, 5_000 + crate::reveal::REVEAL_TIMEOUT_MS);
        assert!(fx.post_sweep && !r.reveal_active());
        r.handle(Event::Sweep, 15_100);
        assert!(all_hidden(&w));
        assert_eq!(r.reveal.deadline(), None);
    }

    #[test]
    fn no_timeout_while_the_taskbar_has_the_focus() {
        let w = world(true, 1);
        let mut r = hidden_guard(&w);
        r.reveal_start(5_000, false, None);
        r.foreground_changed(5_001, Surface::Taskbar);
        assert_eq!(r.next_deadline(), None, "no OS timer needed");
        r.handle(Event::Timer, 600_000);
        assert!(r.reveal_active());
    }

    #[test]
    fn reveal_false_hides_again_and_without_a_reveal_it_does_nothing() {
        let w = world(true, 1);
        let mut r = hidden_guard(&w);
        assert_eq!(r.reveal_stop(), Effects::default());
        r.reveal_start(5_000, false, None);
        let fx = r.reveal_stop();
        assert!(fx.post_sweep && !r.reveal_active());
        r.handle(Event::Sweep, 5_100);
        assert!(all_hidden(&w));
        assert_eq!(r.reveal.deadline(), None);
    }

    #[test]
    fn a_second_reveal_start_renews_the_timeout() {
        let w = world(true, 1);
        let mut r = hidden_guard(&w);
        r.reveal_start(5_000, false, None);
        r.reveal_start(9_000, false, None);
        assert_eq!(
            r.next_deadline(),
            Some(9_000 + crate::reveal::REVEAL_TIMEOUT_MS)
        );
        assert!(
            !r.handle(Event::Timer, 5_000 + crate::reveal::REVEAL_TIMEOUT_MS)
                .post_sweep
        );
        assert!(r.reveal_active());
    }

    #[test]
    fn quit_during_a_reveal_restores_as_usual() {
        let w = world(false, 2);
        let mut r = reactor(&w);
        r.start();
        r.handle(Event::Sweep, 1000);
        r.reveal_start(5_000, false, None);
        let report = r.shutdown().unwrap();
        assert!(report.complete());
        assert!(!r.reveal_active());
        assert_eq!(r.next_deadline(), None);
        assert!(!w.borrow().autohide, "the original auto-hide value is back");
        assert!(w.borrow().visible.iter().all(|v| *v));
        assert!(w.borrow().file.is_none());
    }

    #[test]
    fn explorer_restarting_ends_a_reveal() {
        for ev in [Event::TaskbarCreated, Event::ShellExited] {
            let w = world(true, 1);
            let mut r = hidden_guard(&w);
            r.reveal_start(5_000, false, None);
            r.handle(ev, 5_100);
            assert!(!r.reveal_active(), "{ev:?}");
            assert_eq!(r.reveal.deadline(), None, "{ev:?}");
        }
    }

    // --- 3.7: the Windows taskbar stays until the UI shows a bar ---------------------------------------------------

    /// A guard whose UI just started (a slow GPU start: no bar yet), the sweep of `start` posted but not yet run.
    fn waiting_guard(w: &W) -> Reactor<FakeShell, FakeStore> {
        let mut r = reactor(w);
        r.start();
        r.ui_started(100);
        r
    }

    #[test]
    fn nothing_is_hidden_while_the_ui_shows_no_bar() {
        let w = world(false, 2);
        let mut r = waiting_guard(&w);
        assert!(r.ui_waiting());
        // The first sweep (posted by `start`), the triggers and every timer leave the taskbar and the setting alone.
        for ev in [
            Event::Sweep,
            Event::SettingChange,
            Event::Check,
            Event::Show,
            Event::DisplayChange,
            Event::Sweep,
            Event::Resume,
        ] {
            r.handle(ev, 200);
        }
        r.handle(Event::Sweep, 250);
        r.handle(Event::Timer, 30_000);
        assert!(
            w.borrow().visible.iter().all(|v| *v),
            "the Windows taskbar is the user's taskbar"
        );
        assert_eq!(
            w.borrow().sets,
            0,
            "no ABM_SETSTATE: auto-hide is not turned on either"
        );
        // The paused sweeps gave the "post again" permission back.
        assert!(r.handle(Event::SettingChange, 31_000).post_sweep);
    }

    #[test]
    fn the_ui_saying_ready_hides_the_taskbar_with_one_sweep() {
        let w = world(false, 2);
        let mut r = waiting_guard(&w);
        r.handle(Event::Sweep, 200);
        assert!(w.borrow().visible.iter().all(|v| *v));
        let fx = r.ui_ready();
        assert!(fx.post_sweep, "the hide the wait held back is asked for");
        assert!(!r.ui_waiting());
        r.handle(Event::Sweep, 17_000);
        assert!(
            all_hidden(&w),
            "hidden once the UI shows a bar, 17 s after it started"
        );
        assert!(
            w.borrow().autohide,
            "the auto-hide write the wait held back goes out now"
        );
        // Not evidence of a fight with explorer: the shows during the wait were ours.
        assert!(!r.guard_mut().policy_mut().in_backoff(17_000));
    }

    #[test]
    fn ready_without_a_waiting_ui_changes_nothing() {
        let w = world(true, 1);
        let mut r = reactor(&w); // guard only: no UI was started
        r.start();
        assert!(!r.ui_waiting());
        assert_eq!(r.ui_ready(), Effects::default());
        r.handle(Event::Sweep, 0);
        assert!(
            all_hidden(&w),
            "the guard without a UI hides as it always did"
        );
    }

    #[test]
    fn a_ui_that_exits_gives_the_taskbar_back_until_the_next_one_shows_a_bar() {
        let w = world(true, 2);
        let mut r = hidden_guard(&w);
        r.ui_started(5_000);
        r.ui_ready();
        r.handle(Event::Sweep, 5_100); // already hidden: nothing to do
        r.ui_down(); // the UI crashed
        assert!(
            w.borrow().visible.iter().all(|v| *v),
            "no dbb bar on the screen: the Windows taskbar is shown"
        );
        assert!(r.ui_waiting());
        assert_eq!(r.ui_wait.deadline(), None, "no running UI to wait for");
        r.handle(Event::Show, 5_200);
        r.handle(Event::Sweep, 5_300);
        assert!(
            w.borrow().visible.iter().all(|v| *v),
            "it stays while the respawn is pending"
        );
        assert_eq!(
            r.ui_ready(),
            Effects::default(),
            "a message of the dead UI still in flight is ignored"
        );
        r.ui_started(10_000); // the respawn
        assert!(r.ui_ready().post_sweep);
        r.handle(Event::Sweep, 10_400);
        assert!(all_hidden(&w));
    }

    #[test]
    fn a_ui_that_never_shows_a_bar_is_terminated_at_the_deadline() {
        let w = world(false, 1);
        let mut r = waiting_guard(&w);
        let deadline = 100 + crate::supervise::UI_READY_TIMEOUT_MS;
        assert_eq!(r.next_deadline(), Some(deadline));
        assert!(!r.handle(Event::Timer, deadline - 1).kill_ui);
        let fx = r.handle(Event::Timer, deadline);
        assert!(
            fx.kill_ui,
            "the guard asks for the UI's termination: its exit goes through the respawn policy"
        );
        assert!(
            w.borrow().visible[0],
            "the Windows taskbar was never hidden"
        );
        assert_eq!(r.next_deadline(), None);
        assert!(!r.handle(Event::Timer, deadline + 1).kill_ui, "once");
    }

    #[test]
    fn a_resume_during_the_start_gives_the_ui_a_new_deadline() {
        let w = world(false, 1);
        let mut r = waiting_guard(&w);
        // The machine slept through the first deadline (100 + 90 s) and wakes at 500 s.
        let woke = 500_000;
        assert!(!r.handle(Event::Resume, woke).kill_ui);
        let deadline = woke + crate::supervise::UI_READY_TIMEOUT_MS;
        assert_eq!(r.next_deadline(), Some(deadline));
        assert!(
            !r.handle(Event::Timer, deadline - 1).kill_ui,
            "a healthy UI is not killed at the resume"
        );
        assert!(
            r.handle(Event::Timer, deadline).kill_ui,
            "a UI still without a bar after the full wait is"
        );
        assert!(
            w.borrow().visible[0],
            "the Windows taskbar stayed all along"
        );
    }

    #[test]
    fn a_ready_ui_is_never_terminated_for_being_slow() {
        let w = world(false, 1);
        let mut r = waiting_guard(&w);
        r.ui_ready();
        assert_eq!(r.next_deadline(), None);
        assert!(!r.handle(Event::Timer, u64::MAX / 2).kill_ui);
    }

    #[test]
    fn a_reveal_during_the_wait_ends_without_hiding() {
        let w = world(false, 1);
        let mut r = waiting_guard(&w);
        r.reveal_start(1_000, false, None);
        r.reveal_stop();
        r.handle(Event::Sweep, 1_100);
        assert!(
            w.borrow().visible[0],
            "the end of the reveal asks for a sweep, which the wait still holds back"
        );
    }

    #[test]
    fn quit_while_the_ui_waits_restores_as_usual() {
        let w = world(false, 2);
        let mut r = waiting_guard(&w);
        let report = r.shutdown().unwrap();
        assert!(report.complete());
        assert!(w.borrow().visible.iter().all(|v| *v));
        assert!(w.borrow().file.is_none());
    }

    #[test]
    fn idle_reactor_has_no_deadline_after_a_quiet_start() {
        let w = world(true, 1);
        let mut r = reactor(&w);
        r.start();
        r.handle(Event::Sweep, 0);
        r.handle(Event::Timer, 300);
        r.handle(Event::Timer, 2300);
        assert_eq!(r.next_deadline(), None);
    }
}
