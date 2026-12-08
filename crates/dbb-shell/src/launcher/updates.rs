//! The pending-updates cache (`docs/start-launcher.md` 7.1).
//!
//! The answer is Windows Update's `RebootRequired` (`dbb_win::session::updates::reboot_required`), asked on a worker
//! (`dbb-launcher-wu`) at a panel open when the last answer is older than ten minutes or there is none. Never on a
//! timer, never while the panel is closed. That call has no timeout, so at most one is in flight: while one has not
//! returned, no other starts. A resume from sleep drops the cache (the next open asks again). An answer that arrives
//! after the panel closed is kept for the next open. A failure counts as "not pending" and is one `info` line per
//! session.

use std::time::{Duration, Instant};

/// How long an answer is trusted.
pub(super) const MAX_AGE: Duration = Duration::from_secs(10 * 60);

/// The cache and the one-call-at-a-time rule.
#[derive(Debug, Default)]
pub(super) struct Cache {
    /// The last answer (`true`: updates are waiting for a restart) and when it arrived.
    answer: Option<(bool, Instant)>,
    /// A call has not returned yet.
    in_flight: bool,
    /// Counts the resumes: an answer to a question asked before the last resume is not kept.
    epoch: u64,
    /// The failure line was written.
    failure_logged: bool,
}

impl Cache {
    /// A panel opened at `now`: the epoch to ask under when Windows Update must be asked (no answer, or one older than
    /// ten minutes, and no call in flight), else `None`. Asking marks the call as in flight.
    pub(super) fn ask(&mut self, now: Instant) -> Option<u64> {
        let fresh = self
            .answer
            .is_some_and(|(_, at)| now.saturating_duration_since(at) < MAX_AGE);
        if fresh || self.in_flight {
            return None;
        }
        self.in_flight = true;
        Some(self.epoch)
    }

    /// The worker that [`Cache::ask`] allowed could not be started: no call is in flight, and no answer will come.
    pub(super) fn not_started(&mut self) {
        self.in_flight = false;
    }

    /// The worker's answer to the question asked under `epoch`. Whether [`Cache::pending`] changed.
    pub(super) fn answered(
        &mut self,
        epoch: u64,
        answer: Result<bool, String>,
        now: Instant,
    ) -> bool {
        self.in_flight = false;
        if epoch != self.epoch {
            return false;
        }
        let before = self.pending();
        let pending = answer.unwrap_or_else(|e| {
            if !std::mem::replace(&mut self.failure_logged, true) {
                log::info!("pending updates unknown, counted as none: {e}");
            }
            false
        });
        self.answer = Some((pending, now));
        before != pending
    }

    /// The PC resumed from sleep: the answer is dropped, so the next open asks again. A call in flight still counts as
    /// in flight, and its answer is not kept.
    pub(super) fn resume(&mut self) {
        self.answer = None;
        self.epoch += 1;
    }

    /// Whether the update rows exist right now.
    pub(super) fn pending(&self) -> bool {
        self.answer.is_some_and(|(pending, _)| pending)
    }
}

#[cfg(test)]
mod tests;
