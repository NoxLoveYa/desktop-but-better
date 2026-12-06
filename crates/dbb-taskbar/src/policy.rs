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
mod tests;
