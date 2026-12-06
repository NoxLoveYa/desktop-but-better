//! `impl Guard`: start-up, the auto-hide check, the hide sweep and its steps, the reveal helpers and the restores.

use super::restore::{restore_taskbars, state_claim, RetryOutcome, StateClaim};
use super::{
    on_off, Guard, Identity, RestoreReport, Started, StateStore, SweepOutcome, SweepReport,
};
use crate::os::{Shell, Taskbar};
use crate::policy::{
    AutohideTracker, Observation, Policy, SweepGate, Timings, WriteGate, WriteOutcome,
};
use crate::state::{self, Startup, StateFile};
use crate::{Error, Result};

impl<S: Shell, T: StateStore> Guard<S, T> {
    /// Start-up (6.1): startup selection, then the state file is written **before** any change. Reads
    /// `ABM_GETSTATE` once. A failed state file write is an error and nothing has changed.
    ///
    /// `process_created(pid)`: creation time of the live process `pid`, `None` if it is gone.
    pub fn start(
        mut shell: S,
        store: T,
        timings: Timings,
        me: Identity,
        process_created: impl FnOnce(u32) -> Option<u64>,
    ) -> Result<Started<S, T>> {
        if shell.taskbars().is_empty() {
            return Ok(Started::NoTaskbar);
        }
        let Some(current) = shell.autohide() else {
            log::warn!("start: a taskbar exists but ABM_GETSTATE got no answer; nothing changed, retrying on the next event");
            return Ok(Started::NoAnswer);
        };
        let text = store.read()?;
        let startup = state::select_startup(text.as_deref(), current, process_created);
        match startup {
            Startup::AnotherInstance => {
                log::warn!("another instance is running (state file names a live process); changing nothing");
                return Ok(Started::AnotherInstance);
            }
            Startup::Fresh { .. } => {
                log::info!("start: fresh, original auto-hide {}", on_off(current))
            }
            Startup::Recovered { restore_autohide } => {
                log::warn!(
                    "recovered from unclean exit; original auto-hide {}",
                    on_off(restore_autohide)
                );
            }
            Startup::Corrupt { restore_autohide } => {
                log::error!(
                    "state file unparsable; taking the current auto-hide {}",
                    on_off(restore_autohide)
                );
            }
        }
        let Some(restore) = startup.restore_autohide() else {
            return Ok(Started::AnotherInstance);
        };
        // 6.1: saved before the first ABM_SETSTATE or SW_HIDE. If this fails we have changed nothing.
        store.write(&StateFile {
            pid: me.pid,
            pid_created: me.created,
            restore_autohide: restore,
        })?;

        // Every `restore` above is `<= current`, so the 6.7 step 4 precondition (cache off => restore off) holds.
        let mut tracker = AutohideTracker::new(restore, timings);
        // Seed the cache with the value just read (first read adopts nothing): a sweep never reads ABM_GETSTATE itself.
        tracker.observe(current, 0);
        Ok(Started::Guard(Box::new(Self {
            shell,
            store,
            me,
            policy: Policy::new(timings),
            tracker,
            state_dirty: false,
            persisted: restore,
        })))
    }

    /// The value every restore path puts back (6.7).
    pub fn restore_autohide(&self) -> bool {
        self.tracker.restore_autohide()
    }

    /// The value the state file holds: the tracker's value once its write went through. The panic hook and the
    /// end-session handler get this one (through the atomics), so they agree with the watchdog (9.3).
    pub fn persisted_restore_autohide(&self) -> bool {
        self.persisted
    }

    /// The next check is the confirm check: run [`Guard::check_autohide`] with the first settle timer (5.5).
    pub fn confirm_pending(&self) -> bool {
        self.tracker.confirm_pending()
    }

    pub fn policy_mut(&mut self) -> &mut Policy {
        &mut self.policy
    }

    pub fn tracker(&self) -> &AutohideTracker {
        &self.tracker
    }

    /// The shell, for the OS layer's own needs (shell pid, the hook's taskbar list).
    pub fn shell_mut(&mut self) -> &mut S {
        &mut self.shell
    }

    /// Rebuild the taskbar list on the next use (`WM_DISPLAYCHANGE`, a new taskbar window, 5.1).
    pub fn invalidate_taskbars(&mut self) {
        self.shell.invalidate();
    }

    /// New explorer instance (`TaskbarCreated`, 5.4).
    pub fn explorer_restarted(&mut self) {
        self.shell.invalidate();
        self.tracker.explorer_restarted();
    }

    fn primary(&mut self) -> Option<Taskbar> {
        self.shell.taskbars().iter().find(|t| t.is_primary).cloned()
    }

    fn persist(&mut self) -> Result<()> {
        let restore = self.tracker.restore_autohide();
        self.store.write(&StateFile {
            pid: self.me.pid,
            pid_created: self.me.created,
            restore_autohide: restore,
        })?;
        self.persisted = restore;
        Ok(())
    }

    /// Auto-hide check (6.7 step 2): the only place that reads `ABM_GETSTATE`. Returns `None` when it was skipped (no
    /// primary taskbar, or hung): the cache stays and the next trigger tries again. An adopted change is written to the
    /// state file here, before the caller can send any `ABM_SETSTATE`.
    pub fn check_autohide(&mut self, now: u64) -> Result<Option<Observation>> {
        let Some(primary) = self.primary() else {
            return Ok(None);
        };
        if self.shell.is_hung(&primary) {
            log::debug!("auto-hide check skipped: primary taskbar is hung");
            return Ok(None);
        }
        let Some(current) = self.shell.autohide() else {
            return Ok(None);
        };
        let obs = self.tracker.observe(current, now);
        if let Some(v) = obs.adopted {
            log::info!("adopted auto-hide change: {}", on_off(v));
            self.state_dirty = true;
        }
        match obs.write {
            Some(WriteOutcome::Confirmed) => log::debug!("auto-hide write confirmed"),
            Some(WriteOutcome::Unconfirmed { attempts, capped }) => {
                log::warn!("auto-hide write not confirmed (attempt {attempts})");
                if capped {
                    log::error!("auto-hide write capped: something blocks it; no more writes for this explorer");
                }
            }
            None => {}
        }
        if self.state_dirty {
            self.persist()?; // stays dirty on failure; retried by the next sweep before any write
            self.state_dirty = false;
        }
        Ok(Some(obs))
    }

    /// Hide sweep of 5.2. Runs on the main thread from the sweep message; never from the WinEvent callback.
    pub fn hide_sweep(&mut self, now: u64) -> SweepReport {
        self.hide_sweep_as(now, true)
    }

    /// `evidence`: this sweep has a sign that explorer showed a window after our last hide (a fresh show event, or a
    /// settle check). Without it a hide may only repeat one that explorer has not processed yet (`ShowWindowAsync` is
    /// queued behind a slow `ABM_SETSTATE`), so it does not count towards the fight breaker (5.6).
    pub fn hide_sweep_as(&mut self, now: u64, evidence: bool) -> SweepReport {
        let mut report = SweepReport::default();
        match self.policy.begin_sweep(now) {
            SweepGate::Reentered => {
                report.outcome = SweepOutcome::Reentered;
                return report;
            }
            SweepGate::BackOff { arm_timer_ms } => {
                report.outcome = SweepOutcome::BackOff { arm_timer_ms };
                return report;
            }
            SweepGate::Run => {}
        }
        self.sweep_inner(now, evidence, &mut report);
        report.rerun = self.policy.end_sweep();
        report
    }

    fn sweep_inner(&mut self, now: u64, evidence: bool, report: &mut SweepReport) {
        let Some((taskbars, primary, hung)) = self.sweep_taskbars(now, report) else {
            return;
        };
        let Some((visible, write_now)) =
            self.sweep_gate(now, &taskbars, primary.as_ref(), hung, report)
        else {
            return;
        };
        self.sweep_autohide(now, write_now, primary.as_ref(), report);
        self.sweep_hide(now, &visible, hung, report);
        self.sweep_settle(now, evidence, report);
    }

    /// Steps 1 and 2 of the sweep: the grace log, the taskbars and the inline auto-hide check. `None` when there is no
    /// taskbar (the report says so).
    fn sweep_taskbars(
        &mut self,
        now: u64,
        report: &mut SweepReport,
    ) -> Option<(Vec<Taskbar>, Option<Taskbar>, bool)> {
        if let Some(n) = self.policy.take_absorbed(now) {
            log::info!("auto-hide grace window over: {n} re-show hide(s) after our write did not count towards the breaker");
        }
        // 2. Taskbars (cache refreshed when stale).
        let taskbars: Vec<Taskbar> = self.shell.taskbars().to_vec();
        if taskbars.is_empty() {
            report.outcome = SweepOutcome::NoTaskbars;
            return None;
        }
        let primary = taskbars.iter().find(|t| t.is_primary).cloned();
        let hung = primary.as_ref().is_some_and(|p| self.shell.is_hung(p));

        // Cached auto-hide unknown (first sweep after an explorer restart): run the check inline first.
        if self.tracker.cached().is_none() {
            match self.check_autohide(now) {
                Ok(Some(obs)) => report.reassert = Some(obs.timer),
                Ok(None) => {}
                Err(e) => log::error!("auto-hide check: state file write failed: {e}"),
            }
        }
        Some((taskbars, primary, hung))
    }

    /// Step 3 of the sweep: the visible windows and the auto-hide write gate. `None` when there is nothing to hide and
    /// nothing to write.
    fn sweep_gate(
        &mut self,
        now: u64,
        taskbars: &[Taskbar],
        primary: Option<&Taskbar>,
        hung: bool,
        report: &mut SweepReport,
    ) -> Option<(Vec<Taskbar>, bool)> {
        // 3. Visible windows; stop if there is nothing to hide and nothing to write.
        let visible: Vec<Taskbar> = taskbars
            .iter()
            .filter(|t| self.shell.is_visible(t))
            .cloned()
            .collect();
        let gate = if primary.is_some() && !hung {
            self.tracker.write_gate(now)
        } else {
            WriteGate::Unknown
        };
        let write_now = matches!(gate, WriteGate::Allowed);
        match gate {
            WriteGate::RateLimited { retry_in_ms } | WriteGate::Reassert { retry_in_ms } => {
                report.write_retry_ms = Some(retry_in_ms);
            }
            WriteGate::CapReached => log::debug!("auto-hide write skipped: attempt cap reached"),
            _ => {}
        }
        if visible.is_empty() && !write_now {
            return None;
        }
        Some((visible, write_now))
    }

    /// Step 5 of the sweep: the auto-hide write.
    fn sweep_autohide(
        &mut self,
        now: u64,
        write_now: bool,
        primary: Option<&Taskbar>,
        report: &mut SweepReport,
    ) {
        // 5. Auto-hide first: its state change re-shows the taskbar, and we want that before our hide. Only after the
        //    state file holds the current restore value (an adoption whose write failed is retried here).
        if write_now && self.state_dirty {
            match self.persist() {
                Ok(()) => self.state_dirty = false,
                Err(e) => log::error!("state file write failed; auto-hide not set this sweep: {e}"),
            }
        }
        if write_now && !self.state_dirty {
            if let Some(p) = primary {
                // An attempt counts even if the call fails: a failing call ends at the attempt cap.
                let started = std::time::Instant::now();
                match self.shell.set_autohide(true) {
                    // `now` was stamped before the call, which can block; the window runs from when it returned.
                    Ok(()) => self
                        .policy
                        .open_grace(now + started.elapsed().as_millis() as u64),
                    Err(e) => log::warn!("ABM_SETSTATE failed: {e}"),
                }
                self.tracker.note_write(now);
                report.autohide_written = true;
                log::info!("ABM_SETSTATE auto-hide on (primary {:#x})", p.hwnd);
            }
        }
    }

    /// Steps 6 and 7 of the sweep: the focus move and the hide.
    fn sweep_hide(&mut self, now: u64, visible: &[Taskbar], hung: bool, report: &mut SweepReport) {
        // Steps 6 and 7 are for windows that are shown; "step 5 only" otherwise.
        if !visible.is_empty() {
            // 6. Focus: explorer keeps a focused taskbar shown (5.3).
            if !hung && self.shell.taskbar_is_foreground() && self.policy.try_focus_move(now) {
                match self.shell.move_focus_to_desktop() {
                    Ok(()) => {
                        report.focus_moved = true;
                        log::info!("focus moved to the desktop");
                    }
                    Err(e) => log::warn!("focus move failed: {e}"),
                }
            }
            // 7. Hide.
            for t in visible {
                match self.shell.hide_async(t) {
                    Ok(()) => report.hid += 1,
                    Err(e) => log::debug!("hide failed (window gone?): {e}"),
                }
            }
        }
    }

    /// Step 8 of the sweep: the fight breaker bookkeeping and the settle check.
    fn sweep_settle(&mut self, now: u64, evidence: bool, report: &mut SweepReport) {
        // 8. Fight breaker bookkeeping and the settle check.
        if report.hid > 0 && evidence && self.policy.in_grace(now) {
            // Explorer re-showing after our own ABM_SETSTATE: hide again, but the breaker does not count it (5.6).
            let n = self.policy.note_absorbed();
            log::debug!("hide absorbed by the auto-hide grace window ({n} so far)");
            report.settle_ms = Some(self.policy.arm_settle());
        } else if report.hid > 0 && evidence {
            let h = self.policy.note_hide(now);
            report.settle_ms = Some(h.settle_delay_ms);
            if let Some(b) = h.backoff {
                log::warn!(
                    "fight breaker: {} hiding sweeps in the window, back-off {} ms",
                    b.hides,
                    b.delay_ms
                );
            }
            report.backoff = h.backoff;
        } else if report.hid > 0 || report.autohide_written {
            report.settle_ms = Some(self.policy.arm_settle());
        }
    }

    /// 3.6: show every taskbar window with `SW_SHOWNA`. Changes nothing else (not the auto-hide setting, not the state
    /// file), so every restore path stays valid. Returns `true` when all of them were visible already (no show event
    /// will follow).
    pub fn show_taskbars(&mut self) -> bool {
        let taskbars: Vec<Taskbar> = self.shell.taskbars().to_vec();
        let mut all_visible = true;
        for t in &taskbars {
            if !self.shell.is_visible(t) {
                all_visible = false;
            }
            if let Err(e) = self.shell.show_async(t) {
                log::debug!("reveal: show failed (window gone?): {e}");
            }
        }
        all_visible
    }

    /// 3.6: the focus to the taskbar on the monitor of `point` (the primary one without it). The shell skips a taskbar
    /// that is hung (the call would wait for it).
    pub fn focus_taskbar(&mut self, point: Option<crate::reveal::Point>) {
        if self.primary().is_none() {
            return;
        }
        if let Err(e) = self.shell.focus_taskbar(point) {
            log::warn!("reveal: {e}");
        }
    }

    /// Restore (5.8 steps 2 to 5). The caller has already unhooked and killed its timers (step 1). Deletes the state
    /// file only when everything went through; otherwise `Err(Error::Incomplete)` and the file stays.
    pub fn restore(&mut self) -> Result<RestoreReport> {
        let report = restore_taskbars(&mut self.shell, Some(self.tracker.restore_autohide()));
        if !report.complete() {
            return Err(Error::Incomplete(
                "restore did not complete; state file kept",
            ));
        }
        self.store.delete()?;
        Ok(report)
    }

    /// A retry of a restore that was incomplete (the file was kept): runs only while the state file still names this
    /// process. When it is gone (`--restore` finished) or another process owns it, nothing is sent: the setting may
    /// have changed since and must not be overwritten. A file that cannot be read or understood (corruption: writes are
    /// atomic) keeps the restore possible with the value in memory, but the file stays: its owner is unknown, and the
    /// watchdog finishes the job. A read error (antivirus, sharing lock) is brief and the file is likely still ours:
    /// the restore runs from memory, then the file is read again (see `restore_after_read_error`).
    pub fn retry_restore(&mut self) -> Result<RetryOutcome> {
        let claim = match self.store.read() {
            Ok(text) => state_claim(text.as_deref(), self.me),
            Err(e) => {
                log::warn!("restore retry: the state file cannot be read ({e}); restoring from memory, then reading again");
                return self.restore_after_read_error();
            }
        };
        match claim {
            StateClaim::Ours => self.restore().map(RetryOutcome::Restored),
            StateClaim::Unknown => {
                let report =
                    restore_taskbars(&mut self.shell, Some(self.tracker.restore_autohide()));
                if !report.complete() {
                    return Err(Error::Incomplete(
                        "restore did not complete; state file kept",
                    ));
                }
                Ok(RetryOutcome::RestoredFileKept(report))
            }
            StateClaim::Gone | StateClaim::Other => Ok(RetryOutcome::Skipped(claim)),
        }
    }

    /// The state file could not be read at the start of a retry. Restore with the value in memory, then read the file
    /// again: ours is deleted (a kept file would put the old value over a newer user choice at exit), gone or another
    /// owner's is left alone, still unreadable is `Incomplete` (the caller gives the claim back; a later event retries).
    fn restore_after_read_error(&mut self) -> Result<RetryOutcome> {
        let report = restore_taskbars(&mut self.shell, Some(self.tracker.restore_autohide()));
        if !report.complete() {
            return Err(Error::Incomplete(
                "restore did not complete; state file kept",
            ));
        }
        match self.store.read() {
            Ok(text) => match state_claim(text.as_deref(), self.me) {
                StateClaim::Ours => self.store.delete()?,
                StateClaim::Gone | StateClaim::Other => {}
                // Junk: the owner is unknown, the file stays for the watchdog.
                StateClaim::Unknown => return Ok(RetryOutcome::RestoredFileKept(report)),
            },
            Err(e) => {
                log::warn!("restore retry: the state file still cannot be read ({e}); file kept, retry later");
                return Err(Error::Incomplete(
                    "state file unreadable after restore; file kept",
                ));
            }
        }
        Ok(RetryOutcome::Restored(report))
    }

    /// Show the known taskbar windows that are hidden: no `ABM_GETSTATE`, no `ABM_SETSTATE`, no state file, never blocks.
    pub fn show_hidden_taskbars(&mut self) -> RestoreReport {
        restore_taskbars(&mut self.shell, None)
    }
}
