//! PURE policy: sweep requests, settle schedule, fight breaker, rate limits, `AutohideTracker`
//! (docs/taskbar-hide-restore.md 5.5, 5.6, 6.7). Build step 3. No OS calls; compiles and tests on any OS.
//!
//! Time is a monotonic millisecond count (`GetTickCount64` in production, a plain number in tests). The module never
//! reads a clock and never owns a timer: methods take `now` and return the delay the caller should arm.

use std::collections::VecDeque;

/// Timings and limits of 5.5 and 5.6. All times in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timings {
    /// Settle check delays: the first after a sweep that hid something, the next after the previous one fired.
    pub settle_delays: [u64; 2],
    /// Sliding window for counting sweeps that hid something.
    pub fight_window: u64,
    /// More hiding sweeps than this inside `fight_window` enter back-off.
    pub fight_max_hides: u32,
    pub backoff_start: u64,
    pub backoff_max: u64,
    /// No hide for this long resets the back-off level.
    pub calm_period: u64,
    /// At most one `ABM_SETSTATE` per interval.
    pub autohide_min_interval: u64,
    /// Consecutive unconfirmed writes per explorer instance before writes stop.
    pub autohide_max_attempts: u32,
    /// Wait after an external change to off before setting auto-hide on again.
    pub adopt_reassert_delay: u64,
    pub focus_move_min_interval: u64,
    /// After our own `ABM_SETSTATE` returned, explorer re-shows the taskbar several times; hides inside this window do
    /// not count towards the fight breaker.
    pub autohide_grace: u64,
    /// The UI registers or moves an app bar, or the work area changes: explorer re-lays out and re-shows the taskbar for
    /// this long after the last such event; hides inside it do not count (5.6).
    pub layout_grace: u64,
    /// Upper bound of one run of extensions of the layout grace, counted from its first event: a stream of work-area
    /// broadcasts cannot switch the breaker off for good.
    pub layout_grace_max: u64,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            settle_delays: [300, 2000],
            fight_window: 1000,
            fight_max_hides: 8,
            backoff_start: 250,
            backoff_max: 8000,
            calm_period: 10_000,
            autohide_min_interval: 2000,
            autohide_max_attempts: 3,
            adopt_reassert_delay: 3000,
            focus_move_min_interval: 1000,
            autohide_grace: 300,
            layout_grace: 1500,
            layout_grace_max: 6000,
        }
    }
}

/// What `Policy::begin_sweep` tells the caller (5.2 step 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SweepGate {
    /// Run the sweep; call `end_sweep` when it is done.
    Run,
    /// A sweep is already running (re-entry). Nothing to do now; `end_sweep` of the running sweep asks for a rerun.
    Reentered,
    /// In back-off: stop. `arm_timer_ms` is `Some` only the first time in a back-off: arm one timer for that long.
    BackOff { arm_timer_ms: Option<u64> },
}

/// Entry into back-off (5.6): log it once at `warn`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackoffEntry {
    /// Hiding sweeps counted in the window (more than `fight_max_hides`).
    pub hides: u32,
    pub delay_ms: u64,
}

/// Result of `Policy::note_hide`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HideReport {
    pub backoff: Option<BackoffEntry>,
    /// Arm the settle timer for this long (restarts the schedule).
    pub settle_delay_ms: u64,
}

/// Sweep coalescing, settle schedule, fight breaker and focus rate limit. One per guard, owned by the main thread.
#[derive(Debug, Clone)]
pub struct Policy {
    t: Timings,
    /// A sweep message is posted or owed and has not started yet.
    pending: bool,
    in_sweep: bool,
    rerun: bool,
    /// Index of the next settle delay; `settle_delays.len()` means nothing more is scheduled.
    settle_next: usize,
    hides: VecDeque<u64>,
    last_hide: Option<u64>,
    /// Number of back-offs entered in a row; picks the next delay.
    backoff_level: u32,
    backoff_until: Option<u64>,
    backoff_timer_armed: bool,
    last_focus_move: Option<u64>,
    /// The last focus request of a reveal (3.6): its own limit, so a reveal and a hide sweep never block each other.
    last_reveal_focus: Option<u64>,
    /// End of the grace window after our own auto-hide write (5.6).
    grace_until: Option<u64>,
    /// When the current run of grace extensions began (`extend_grace`), for `layout_grace_max`.
    grace_started: Option<u64>,
    /// Hiding sweeps absorbed by the grace window since it opened.
    absorbed: u32,
}

impl Policy {
    pub fn new(t: Timings) -> Self {
        Self {
            t,
            pending: false,
            in_sweep: false,
            rerun: false,
            settle_next: t.settle_delays.len(),
            hides: VecDeque::new(),
            last_hide: None,
            backoff_level: 0,
            backoff_until: None,
            backoff_timer_armed: false,
            last_focus_move: None,
            last_reveal_focus: None,
            grace_until: None,
            grace_started: None,
            absorbed: 0,
        }
    }

    pub fn timings(&self) -> &Timings {
        &self.t
    }

    /// A trigger wants a hide sweep (5.4). Returns `true` if the caller must post `WM_APP_HIDE_SWEEP`; `false` if one
    /// is already pending, so a burst of triggers is one sweep.
    pub fn request_sweep(&mut self) -> bool {
        if self.pending {
            false
        } else {
            self.pending = true;
            true
        }
    }

    /// A posted sweep arrived and was dropped without running (the Windows taskbar is revealed, 3.6): the next trigger
    /// posts again.
    pub fn cancel_pending(&mut self) {
        self.pending = false;
    }

    /// The posted sweep message arrived (5.2). Clears `pending`.
    pub fn begin_sweep(&mut self, now: u64) -> SweepGate {
        if self.in_sweep {
            self.rerun = true;
            return SweepGate::Reentered;
        }
        self.pending = false;
        if let Some(until) = self.backoff_until {
            if now < until {
                let arm = !self.backoff_timer_armed;
                self.backoff_timer_armed = true;
                return SweepGate::BackOff {
                    arm_timer_ms: arm.then(|| until - now),
                };
            }
            self.backoff_until = None;
            self.backoff_timer_armed = false;
        }
        self.in_sweep = true;
        SweepGate::Run
    }

    /// The sweep finished (also call it after a `Run` that stopped early). Returns `true` if a request came in while it
    /// ran through re-entry; the caller then calls `request_sweep` again.
    pub fn end_sweep(&mut self) -> bool {
        self.in_sweep = false;
        std::mem::take(&mut self.rerun)
    }

    /// A sweep hid at least one window (5.2 step 8): fight breaker bookkeeping and the settle schedule restart.
    pub fn note_hide(&mut self, now: u64) -> HideReport {
        if self
            .last_hide
            .is_some_and(|l| now.saturating_sub(l) >= self.t.calm_period)
        {
            self.backoff_level = 0;
        }
        self.last_hide = Some(now);
        while self
            .hides
            .front()
            .is_some_and(|&h| now.saturating_sub(h) >= self.t.fight_window)
        {
            self.hides.pop_front();
        }
        self.hides.push_back(now);
        let count = self.hides.len() as u32;
        let mut backoff = None;
        if count > self.t.fight_max_hides {
            let delay = self.backoff_delay();
            self.backoff_level = self.backoff_level.saturating_add(1).min(32);
            self.backoff_until = Some(now + delay);
            self.backoff_timer_armed = false;
            // A fresh window after the back-off: the next entry needs another full set of hides.
            self.hides.clear();
            backoff = Some(BackoffEntry {
                hides: count,
                delay_ms: delay,
            });
        }
        HideReport {
            backoff,
            settle_delay_ms: self.arm_settle(),
        }
    }

    /// Our `ABM_SETSTATE` returned at `returned_at` (a clock reading taken after the call, which can block for about
    /// 400 ms): hiding sweeps for `autohide_grace` from then on are explorer applying our change (5.6).
    pub fn open_grace(&mut self, returned_at: u64) {
        let until = returned_at.saturating_add(self.t.autohide_grace);
        if !self.in_grace(returned_at) {
            self.grace_started = Some(returned_at);
        }
        self.grace_until = Some(self.grace_until.map_or(until, |u| u.max(until)));
        self.absorbed = 0;
    }

    /// The UI registered or moved an app bar, or the work area changed, at `now`: explorer re-lays out and re-shows the
    /// taskbar (5.6). Opens the grace window, or pushes its end to `layout_grace` after `now`; a run of extensions
    /// ends `layout_grace_max` after its first event, so a stream of events cannot keep the breaker off.
    pub fn extend_grace(&mut self, now: u64) {
        if !self.in_grace(now) {
            self.grace_started = Some(now);
        }
        let started = self.grace_started.unwrap_or(now);
        let until = now
            .saturating_add(self.t.layout_grace)
            .min(started.saturating_add(self.t.layout_grace_max));
        if self.grace_until.is_none_or(|u| until > u) {
            self.grace_until = Some(until);
        }
    }

    /// The UI process (re)started, which is our own doing: forget the fight history and the back-off level, so a
    /// respawn never inherits the back-off of the process before it (5.6).
    pub fn reset_fight(&mut self) {
        self.hides.clear();
        self.last_hide = None;
        self.backoff_level = 0;
        self.backoff_until = None;
        self.backoff_timer_armed = false;
    }

    pub fn in_grace(&self, now: u64) -> bool {
        self.grace_until.is_some_and(|u| now < u)
    }

    /// A hiding sweep inside the grace window: not counted by the breaker. Returns the count so far.
    pub fn note_absorbed(&mut self) -> u32 {
        self.absorbed += 1;
        self.absorbed
    }

    /// Once the window is over, the number of hides it absorbed (once), for the log.
    pub fn take_absorbed(&mut self, now: u64) -> Option<u32> {
        if self.absorbed == 0 || self.in_grace(now) {
            return None;
        }
        Some(std::mem::take(&mut self.absorbed))
    }

    fn backoff_delay(&self) -> u64 {
        let factor = 1u64 << self.backoff_level.min(32);
        self.t
            .backoff_start
            .saturating_mul(factor)
            .min(self.t.backoff_max)
    }

    /// Back-off level (0 before the first back-off of a streak).
    pub fn backoff_level(&self) -> u32 {
        self.backoff_level
    }

    pub fn in_backoff(&self, now: u64) -> bool {
        self.backoff_until.is_some_and(|u| now < u)
    }

    /// Restarts the settle schedule and returns the first delay. `note_hide` calls it; call it directly after a sweep
    /// that only wrote auto-hide (so the confirm check has a timer, 5.5).
    pub fn arm_settle(&mut self) -> u64 {
        self.settle_next = 1;
        self.t.settle_delays[0]
    }

    /// The settle timer fired: the caller runs a sweep (and the confirm check if the tracker asks for it). Returns the
    /// delay of the next settle timer, or `None` when the schedule is over.
    pub fn on_settle_timer(&mut self) -> Option<u64> {
        let d = self.t.settle_delays.get(self.settle_next).copied();
        if d.is_some() {
            self.settle_next += 1;
        }
        d
    }

    /// Focus rate limit (5.3 step 6). `true` means "move the focus now" and records the move.
    pub fn try_focus_move(&mut self, now: u64) -> bool {
        if self
            .last_focus_move
            .is_some_and(|l| now.saturating_sub(l) < self.t.focus_move_min_interval)
        {
            return false;
        }
        self.last_focus_move = Some(now);
        true
    }

    /// The same rate limit for the focus request of "Show Windows taskbar" (3.6): repeated `DBB_REVEAL_TASKBAR(1)`
    /// cannot take the focus in a loop. `true` means "request the focus now" and records it.
    pub fn try_reveal_focus(&mut self, now: u64) -> bool {
        if self
            .last_reveal_focus
            .is_some_and(|l| now.saturating_sub(l) < self.t.focus_move_min_interval)
        {
            return false;
        }
        self.last_reveal_focus = Some(now);
        true
    }
}

/// Why the sweep may or may not send `ABM_SETSTATE` now (5.2 step 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteGate {
    /// The cached value is unknown: run the auto-hide check first.
    Unknown,
    /// Auto-hide is already on.
    NotNeeded,
    Allowed,
    /// Last write was less than `autohide_min_interval` ago.
    RateLimited {
        retry_in_ms: u64,
    },
    /// Re-assert delay after an external change to off.
    Reassert {
        retry_in_ms: u64,
    },
    /// `autohide_max_attempts` consecutive unconfirmed writes: stop setting it (log `error` once, `capped` below).
    CapReached,
}

/// What to do with the one-shot `ADOPT_REASSERT_DELAY` timer after `observe`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReassertTimer {
    Unchanged,
    Arm(u64),
    Cancel,
}

/// Verdict on our last write, given by the first check after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteOutcome {
    Confirmed,
    /// Read off after our write. `capped` is true when this reached the cap (log `error`).
    Unconfirmed {
        attempts: u32,
        capped: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Observation {
    /// `Some(v)`: `restore_autohide` is now `v`; persist it (state file first, then the atomic) and log `info`.
    pub adopted: Option<bool>,
    pub timer: ReassertTimer,
    pub write: Option<WriteOutcome>,
}

/// Auto-hide cache, expected-state token, adoption of user changes, write limits (6.7, 5.6).
#[derive(Debug, Clone)]
pub struct AutohideTracker {
    t: Timings,
    restore: bool,
    /// The last value read or written (the expected-state token).
    last_seen: Option<bool>,
    last_write: Option<u64>,
    /// We wrote since the last check: the next check is the confirm check.
    awaiting_confirm: bool,
    /// A write of ours may still be on its way. While set, a read of off is a stale read and a read of on is our
    /// write arriving; neither is a user change. Cleared by a read of on.
    landing: bool,
    unconfirmed: u32,
    reassert_until: Option<u64>,
}

impl AutohideTracker {
    /// `restore_autohide` comes from the start-up selection (6.1). Callers keep the 6.7 step 4 precondition: when the
    /// cache is off, `restore_autohide` is off too.
    pub fn new(restore_autohide: bool, t: Timings) -> Self {
        Self {
            t,
            restore: restore_autohide,
            last_seen: None,
            last_write: None,
            awaiting_confirm: false,
            landing: false,
            unconfirmed: 0,
            reassert_until: None,
        }
    }

    pub fn restore_autohide(&self) -> bool {
        self.restore
    }

    /// The cached auto-hide value (`None` = unknown, run the check).
    pub fn cached(&self) -> Option<bool> {
        self.last_seen
    }

    /// The next check is the confirm check after our write: run it with the first settle timer (5.5).
    pub fn confirm_pending(&self) -> bool {
        self.awaiting_confirm
    }

    pub fn unconfirmed_writes(&self) -> u32 {
        self.unconfirmed
    }

    /// New explorer instance (`TaskbarCreated`, 5.4): forget the cache and the attempt count. The caller also kills
    /// the re-assert timer. The write rate limit stays.
    pub fn explorer_restarted(&mut self) {
        self.last_seen = None;
        self.awaiting_confirm = false;
        self.landing = false;
        self.unconfirmed = 0;
        self.reassert_until = None;
    }

    /// May the sweep send `ABM_SETSTATE` (on) now? Cap, then re-assert delay, then rate limit.
    pub fn write_gate(&self, now: u64) -> WriteGate {
        match self.last_seen {
            None => return WriteGate::Unknown,
            Some(true) => return WriteGate::NotNeeded,
            Some(false) => {}
        }
        if self.unconfirmed >= self.t.autohide_max_attempts {
            return WriteGate::CapReached;
        }
        if let Some(until) = self.reassert_until {
            if now < until {
                return WriteGate::Reassert {
                    retry_in_ms: until - now,
                };
            }
        }
        if let Some(w) = self.last_write {
            let age = now.saturating_sub(w);
            if age < self.t.autohide_min_interval {
                return WriteGate::RateLimited {
                    retry_in_ms: self.t.autohide_min_interval - age,
                };
            }
        }
        WriteGate::Allowed
    }

    /// The sweep sent `ABM_SETSTATE` (on): the token becomes on. The caller then arms the settle timer
    /// (`Policy::arm_settle` if nothing was hidden).
    pub fn note_write(&mut self, now: u64) {
        self.last_seen = Some(true);
        self.last_write = Some(now);
        self.awaiting_confirm = true;
        self.landing = true;
    }

    /// The auto-hide check read `current` from `ABM_GETSTATE` (6.7 step 3).
    pub fn observe(&mut self, current: bool, now: u64) -> Observation {
        let mut out = Observation {
            adopted: None,
            timer: ReassertTimer::Unchanged,
            write: None,
        };
        let was_landing = self.landing;

        if self.awaiting_confirm {
            self.awaiting_confirm = false;
            if current {
                self.unconfirmed = 0;
                out.write = Some(WriteOutcome::Confirmed);
            } else {
                self.unconfirmed = self.unconfirmed.saturating_add(1);
                out.write = Some(WriteOutcome::Unconfirmed {
                    attempts: self.unconfirmed,
                    capped: self.unconfirmed >= self.t.autohide_max_attempts,
                });
            }
        } else if current {
            self.unconfirmed = 0;
        }
        if current {
            self.landing = false;
        }

        let prev = self.last_seen.replace(current);
        let Some(prev) = prev else { return out };
        if prev == current || was_landing {
            return out;
        }
        // Someone else changed it.
        if current != self.restore {
            self.restore = current;
            out.adopted = Some(current);
        }
        if current {
            self.reassert_until = None;
            out.timer = ReassertTimer::Cancel;
        } else {
            let d = self.t.adopt_reassert_delay;
            self.reassert_until = Some(now + d);
            out.timer = ReassertTimer::Arm(d);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> Policy {
        Policy::new(Timings::default())
    }

    fn tracker(restore: bool) -> AutohideTracker {
        AutohideTracker::new(restore, Timings::default())
    }

    // ---- Policy: coalescing

    #[test]
    fn one_sweep_per_burst() {
        let mut p = policy();
        assert!(p.request_sweep());
        for _ in 0..50 {
            assert!(!p.request_sweep());
        }
        assert_eq!(p.begin_sweep(0), SweepGate::Run);
        assert!(!p.end_sweep());
        // pending cleared at the start: the next request posts again
        assert!(p.request_sweep());
    }

    #[test]
    fn request_during_sweep_posts_a_new_one() {
        let mut p = policy();
        assert!(p.request_sweep());
        assert_eq!(p.begin_sweep(0), SweepGate::Run);
        assert!(p.request_sweep());
        assert!(!p.end_sweep());
    }

    #[test]
    fn reentered_sweep_asks_for_a_rerun() {
        let mut p = policy();
        p.request_sweep();
        assert_eq!(p.begin_sweep(0), SweepGate::Run);
        assert_eq!(p.begin_sweep(0), SweepGate::Reentered);
        assert!(p.end_sweep());
        assert!(!p.end_sweep());
    }

    // ---- Policy: settle schedule

    #[test]
    fn settle_schedule_300_then_2000_then_nothing() {
        let mut p = policy();
        assert_eq!(p.note_hide(0).settle_delay_ms, 300);
        assert_eq!(p.on_settle_timer(), Some(2000));
        assert_eq!(p.on_settle_timer(), None);
        assert_eq!(p.on_settle_timer(), None);
    }

    #[test]
    fn idle_policy_has_no_settle_timer() {
        let mut p = policy();
        assert_eq!(p.on_settle_timer(), None);
    }

    #[test]
    fn new_hide_restarts_the_settle_schedule() {
        let mut p = policy();
        p.note_hide(0);
        assert_eq!(p.on_settle_timer(), Some(2000));
        assert_eq!(p.note_hide(400).settle_delay_ms, 300);
        assert_eq!(p.on_settle_timer(), Some(2000));
        assert_eq!(p.on_settle_timer(), None);
    }

    #[test]
    fn arm_settle_without_hide_starts_the_schedule() {
        let mut p = policy();
        assert_eq!(p.arm_settle(), 300);
        assert_eq!(p.on_settle_timer(), Some(2000));
        assert_eq!(p.on_settle_timer(), None);
    }

    // ---- Policy: fight breaker

    #[test]
    fn eight_hides_in_a_window_are_fine_the_ninth_enters_backoff() {
        let mut p = policy();
        for i in 0..8 {
            assert_eq!(p.note_hide(i * 100).backoff, None, "hide {i}");
        }
        // 9th hide at 799 ms: all 9 inside 1000 ms
        let r = p.note_hide(799);
        assert_eq!(
            r.backoff,
            Some(BackoffEntry {
                hides: 9,
                delay_ms: 250
            })
        );
        assert!(p.in_backoff(799));
    }

    #[test]
    fn grace_window_runs_from_the_write_and_reports_absorbed_hides_once() {
        let mut p = Policy::new(Timings::default());
        assert!(!p.in_grace(0));
        p.open_grace(1400); // the write returned at 1400
        assert!(p.in_grace(1400) && p.in_grace(1699));
        assert!(!p.in_grace(1700));
        assert_eq!(p.take_absorbed(1500), None);
        assert_eq!(p.note_absorbed(), 1);
        assert_eq!(p.note_absorbed(), 2);
        assert_eq!(p.take_absorbed(1500), None, "still inside the window");
        assert_eq!(p.take_absorbed(1700), Some(2));
        assert_eq!(p.take_absorbed(1800), None, "reported once");
        p.note_absorbed();
        p.open_grace(5000); // a new write starts a new count
        assert_eq!(p.take_absorbed(6000), None);
    }

    #[test]
    fn layout_grace_opens_extends_and_is_capped() {
        let mut p = policy();
        p.extend_grace(1000);
        assert!(p.in_grace(1000) && p.in_grace(2499));
        assert!(!p.in_grace(2500));
        p.extend_grace(2000); // a later event pushes the end
        assert!(p.in_grace(3499) && !p.in_grace(3500));
        // a stream of events stops at 6000 ms after the first one (1000 + 6000)
        for t in (3000..7000).step_by(500) {
            p.extend_grace(t);
        }
        assert!(p.in_grace(6999) && !p.in_grace(7000));
        // the window is over: the next event starts a new run
        p.extend_grace(7000);
        assert!(p.in_grace(8499) && !p.in_grace(8500));
    }

    #[test]
    fn layout_grace_never_shortens_the_autohide_grace() {
        let mut p = policy();
        p.open_grace(1000); // until 1300
        p.extend_grace(1100); // until 2600
        assert!(p.in_grace(2599));
        let mut p = policy();
        p.extend_grace(1000); // until 2500
        p.open_grace(1100); // a write: until 1400, the longer window stays
        assert!(p.in_grace(2499) && !p.in_grace(2500));
    }

    #[test]
    fn reset_fight_clears_the_hides_and_the_backoff_level() {
        let mut p = policy();
        let mut now = 0;
        for _ in 0..2 {
            while p.note_hide(now).backoff.is_none() {}
            now += 100;
        }
        assert_eq!(p.backoff_level(), 2);
        assert!(p.in_backoff(now));
        p.reset_fight();
        assert_eq!(p.backoff_level(), 0);
        assert!(!p.in_backoff(now));
        // the next entry starts at the first delay again and needs a full set of hides
        for i in 0..8 {
            assert_eq!(p.note_hide(now + i).backoff, None);
        }
        assert_eq!(p.note_hide(now + 8).backoff.map(|b| b.delay_ms), Some(250));
    }

    #[test]
    fn slow_hides_never_enter_backoff() {
        let mut p = policy();
        for i in 0..100 {
            // 9 hides never fit in 1000 ms at 200 ms spacing
            assert_eq!(p.note_hide(i * 200).backoff, None);
        }
    }

    #[test]
    fn window_boundary_is_exclusive() {
        let mut p = policy();
        for _ in 0..8 {
            p.note_hide(0);
        }
        // exactly fight_window later the old hides are out
        assert_eq!(p.note_hide(1000).backoff, None);
    }

    #[test]
    fn backoff_gates_sweeps_and_arms_one_timer() {
        let mut p = policy();
        for _ in 0..9 {
            p.note_hide(0);
        }
        assert!(p.request_sweep());
        assert_eq!(
            p.begin_sweep(10),
            SweepGate::BackOff {
                arm_timer_ms: Some(240)
            }
        );
        assert!(p.request_sweep());
        assert_eq!(p.begin_sweep(20), SweepGate::BackOff { arm_timer_ms: None });
        // expiry: next sweep runs
        assert!(p.request_sweep());
        assert_eq!(p.begin_sweep(250), SweepGate::Run);
        assert!(!p.in_backoff(250));
    }

    #[test]
    fn backoff_doubles_up_to_the_cap() {
        let mut p = policy();
        let mut now = 0;
        let mut delays = Vec::new();
        for _ in 0..8 {
            let mut entry = None;
            while entry.is_none() {
                entry = p.note_hide(now).backoff;
            }
            let d = entry.map_or(0, |e| e.delay_ms);
            delays.push(d);
            now += d; // back-off over; stays well under the 10 s calm period
        }
        assert_eq!(delays, [250, 500, 1000, 2000, 4000, 8000, 8000, 8000]);
    }

    #[test]
    fn calm_period_resets_the_level() {
        let mut p = policy();
        let mut now = 0;
        for _ in 0..2 {
            while p.note_hide(now).backoff.is_none() {}
            now += 1000;
        }
        assert_eq!(p.backoff_level(), 2);
        now += 10_000;
        // first hide after calm resets the level; next entry is 250 again
        let mut entry = None;
        while entry.is_none() {
            entry = p.note_hide(now).backoff;
        }
        assert_eq!(entry.map(|e| e.delay_ms), Some(250));
    }

    #[test]
    fn less_than_calm_period_keeps_the_level() {
        let mut p = policy();
        let mut now = 0;
        while p.note_hide(now).backoff.is_none() {}
        now += 9_999;
        let mut entry = None;
        while entry.is_none() {
            entry = p.note_hide(now).backoff;
        }
        assert_eq!(entry.map(|e| e.delay_ms), Some(500));
    }

    // ---- Policy: focus rate limit

    #[test]
    fn focus_move_once_per_interval() {
        let mut p = policy();
        assert!(p.try_focus_move(5000));
        assert!(!p.try_focus_move(5000));
        assert!(!p.try_focus_move(5999));
        assert!(p.try_focus_move(6000));
        assert!(!p.try_focus_move(6001));
    }

    #[test]
    fn reveal_focus_has_its_own_limit_once_per_interval() {
        let mut p = policy();
        assert!(p.try_focus_move(5000));
        assert!(
            p.try_reveal_focus(5000),
            "a sweep's focus move does not block a reveal"
        );
        assert!(!p.try_reveal_focus(5999));
        assert!(!p.try_focus_move(5500));
        assert!(p.try_reveal_focus(6000));
        assert!(!p.try_reveal_focus(6001));
    }

    // ---- AutohideTracker

    #[test]
    fn first_read_adopts_nothing() {
        for (restore, current) in [(false, false), (false, true), (true, true), (true, false)] {
            let mut a = tracker(restore);
            let o = a.observe(current, 0);
            assert_eq!(o.adopted, None);
            assert_eq!(o.timer, ReassertTimer::Unchanged);
            assert_eq!(a.restore_autohide(), restore);
            assert_eq!(a.cached(), Some(current));
        }
    }

    #[test]
    fn read_equal_to_token_adopts_nothing() {
        let mut a = tracker(true);
        a.observe(true, 0);
        let o = a.observe(true, 10);
        assert_eq!(o.adopted, None);
        assert_eq!(o.timer, ReassertTimer::Unchanged);
    }

    #[test]
    fn external_off_adopts_off_and_arms_reassert() {
        let mut a = tracker(true);
        a.observe(true, 0);
        let o = a.observe(false, 100);
        assert_eq!(o.adopted, Some(false));
        assert_eq!(o.timer, ReassertTimer::Arm(3000));
        assert!(!a.restore_autohide());
        assert_eq!(a.write_gate(100), WriteGate::Reassert { retry_in_ms: 3000 });
        assert_eq!(a.write_gate(3099), WriteGate::Reassert { retry_in_ms: 1 });
        assert_eq!(a.write_gate(3100), WriteGate::Allowed);
    }

    #[test]
    fn external_on_within_delay_adopts_on_and_cancels() {
        let mut a = tracker(true);
        a.observe(true, 0);
        a.observe(false, 100);
        let o = a.observe(true, 1000);
        assert_eq!(o.adopted, Some(true));
        assert_eq!(o.timer, ReassertTimer::Cancel);
        assert!(a.restore_autohide());
        assert_eq!(a.write_gate(1000), WriteGate::NotNeeded);
    }

    #[test]
    fn external_off_equal_to_restore_still_arms_reassert() {
        // restore off, our write landed (token on), user turns it off: nothing to adopt, delay still applies
        let mut a = tracker(false);
        a.observe(false, 0);
        a.note_write(10);
        assert_eq!(a.observe(true, 310).write, Some(WriteOutcome::Confirmed));
        let o = a.observe(false, 5000);
        assert_eq!(o.adopted, None);
        assert_eq!(o.timer, ReassertTimer::Arm(3000));
    }

    #[test]
    fn stale_off_after_own_write_changes_nothing() {
        let mut a = tracker(false);
        a.observe(false, 0);
        assert_eq!(a.write_gate(0), WriteGate::Allowed);
        a.note_write(0);
        assert_eq!(a.cached(), Some(true));
        assert_eq!(a.write_gate(1), WriteGate::NotNeeded);
        let o = a.observe(false, 300);
        assert_eq!(o.adopted, None);
        assert_eq!(o.timer, ReassertTimer::Unchanged);
        assert_eq!(
            o.write,
            Some(WriteOutcome::Unconfirmed {
                attempts: 1,
                capped: false
            })
        );
        assert!(!a.restore_autohide());
        // the write lands late: still not a user change
        let o = a.observe(true, 3000);
        assert_eq!(o.adopted, None);
        assert_eq!(o.timer, ReassertTimer::Unchanged);
        assert!(!a.restore_autohide());
        assert_eq!(a.unconfirmed_writes(), 0);
    }

    #[test]
    fn user_change_after_landing_is_adopted_again() {
        let mut a = tracker(false);
        a.observe(false, 0);
        a.note_write(0);
        a.observe(true, 300);
        // user flips on -> off -> on later: now ordinary external changes
        assert_eq!(a.observe(false, 5000).timer, ReassertTimer::Arm(3000));
        let o = a.observe(true, 6000);
        assert_eq!(o.adopted, Some(true));
        assert!(a.restore_autohide());
    }

    #[test]
    fn write_rate_limit() {
        let mut a = tracker(false);
        a.observe(false, 0);
        a.note_write(1000);
        a.observe(false, 1300); // unconfirmed, cache off again
        assert_eq!(
            a.write_gate(1300),
            WriteGate::RateLimited { retry_in_ms: 1700 }
        );
        assert_eq!(
            a.write_gate(2999),
            WriteGate::RateLimited { retry_in_ms: 1 }
        );
        assert_eq!(a.write_gate(3000), WriteGate::Allowed);
    }

    #[test]
    fn attempt_cap_after_three_unconfirmed_writes() {
        let mut a = tracker(false);
        a.observe(false, 0);
        let mut now = 0;
        for n in 1..=3u32 {
            assert_eq!(a.write_gate(now), WriteGate::Allowed, "write {n}");
            a.note_write(now);
            assert!(a.confirm_pending());
            let o = a.observe(false, now + 300);
            assert_eq!(
                o.write,
                Some(WriteOutcome::Unconfirmed {
                    attempts: n,
                    capped: n == 3
                })
            );
            assert!(!a.confirm_pending());
            now += 2000;
        }
        assert_eq!(a.write_gate(now), WriteGate::CapReached);
        assert_eq!(a.write_gate(now + 100_000), WriteGate::CapReached);
    }

    #[test]
    fn confirmed_write_resets_the_count() {
        let mut a = tracker(false);
        a.observe(false, 0);
        for i in 0..2 {
            a.note_write(i * 2000);
            a.observe(false, i * 2000 + 300);
        }
        assert_eq!(a.unconfirmed_writes(), 2);
        a.note_write(4000);
        assert_eq!(a.observe(true, 4300).write, Some(WriteOutcome::Confirmed));
        assert_eq!(a.unconfirmed_writes(), 0);
    }

    #[test]
    fn explorer_restart_resets_cache_and_cap_but_not_the_rate_limit() {
        let mut a = tracker(false);
        a.observe(false, 0);
        for i in 0..3 {
            a.note_write(i * 2000);
            a.observe(false, i * 2000 + 300);
        }
        assert_eq!(a.write_gate(10_000), WriteGate::CapReached);
        a.explorer_restarted();
        assert_eq!(a.cached(), None);
        assert_eq!(a.write_gate(10_000), WriteGate::Unknown);
        a.observe(false, 10_000);
        assert_eq!(a.write_gate(10_000), WriteGate::Allowed);
        assert_eq!(
            a.write_gate(4_100),
            WriteGate::RateLimited { retry_in_ms: 1900 }
        );
    }

    #[test]
    fn unknown_cache_asks_for_a_check() {
        assert_eq!(tracker(false).write_gate(0), WriteGate::Unknown);
    }

    // ---- The self-write invariant (6.7 step 4), generated sequences

    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0 >> 33
        }
    }

    /// No user action at all: only our writes and reads, with reads that are stale for a random number of checks, or
    /// forever (a policy that blocks the write). `restore_autohide` must never change and nothing is adopted.
    #[test]
    fn self_write_never_changes_restore_over_generated_sequences() {
        for seed in 0..300u64 {
            let mut rng = Lcg(seed + 1);
            let blocked = rng.next().is_multiple_of(4);
            let mut a = tracker(false);
            let mut world = false; // what a read returns once landed
            let mut lands_in: Option<u32> = None;
            let mut now = 0u64;
            for step in 0..200 {
                now += rng.next() % 1500;
                if rng.next().is_multiple_of(2) {
                    // sweep: write when allowed
                    match a.write_gate(now) {
                        WriteGate::Unknown => {
                            let o = a.observe(world, now);
                            assert_eq!(o.adopted, None, "seed {seed} step {step}");
                        }
                        WriteGate::Allowed => {
                            a.note_write(now);
                            if !blocked && !world {
                                lands_in = Some((rng.next() % 4) as u32);
                            }
                        }
                        _ => {}
                    }
                } else {
                    if let Some(n) = lands_in {
                        if n == 0 {
                            world = true;
                            lands_in = None;
                        } else {
                            lands_in = Some(n - 1);
                        }
                    }
                    let o = a.observe(world, now);
                    assert_eq!(o.adopted, None, "seed {seed} step {step}");
                    assert_eq!(o.timer, ReassertTimer::Unchanged, "seed {seed} step {step}");
                }
                assert!(!a.restore_autohide(), "seed {seed} step {step}");
            }
        }
    }

    /// With user actions mixed in, restore always equals the last value the user set (the user's changes are the only
    /// way it moves), as long as the user changes are read before our next write lands.
    #[test]
    fn restore_follows_user_changes_when_no_write_is_in_flight() {
        for seed in 0..300u64 {
            let mut rng = Lcg(seed + 1000);
            let mut a = tracker(true);
            let mut world = true;
            a.observe(world, 0);
            let mut now = 0u64;
            for step in 0..100 {
                now += 1 + rng.next() % 5000;
                world = rng.next().is_multiple_of(2);
                let before = a.cached();
                let o = a.observe(world, now);
                if before != Some(world) {
                    assert_eq!(a.restore_autohide(), world, "seed {seed} step {step}");
                    assert_eq!(
                        o.timer == ReassertTimer::Cancel,
                        world,
                        "seed {seed} step {step}"
                    );
                } else {
                    assert_eq!(o.adopted, None);
                }
            }
        }
    }
}
