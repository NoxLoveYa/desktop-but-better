//! One request in flight at a time, with a dirty flag. A burst of events asks for the same thing again and again; if
//! each ask replaced the last, an answer would never be the newest one and a busy session would never be read. Here the
//! first ask runs, the later ones only mark it dirty, and the answer is applied and asked for again once.
//!
//! A request that never answers (a player that hangs) must not block the session forever: after [`STALL`] the next ask
//! takes over and the old answer, should it come, is stale.

use std::time::{Duration, Instant};

use windows::core::{Interface, RuntimeType};
use windows_future::{IAsyncInfo, IAsyncOperation};

/// A request that has not answered after this long is given up on at the next ask.
pub(super) const STALL: Duration = Duration::from_secs(10);

/// What an answer means for the flight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Finish {
    /// Not the answer of the current request (a newer one began, or the flight was reset): ignore it.
    Stale,
    /// The answer of the current request; nothing was asked meanwhile.
    Done,
    /// The answer of the current request; something was asked meanwhile: apply it, then ask again.
    Again,
}

#[derive(Debug, Default)]
pub(super) struct Flight {
    seq: u64,
    since: Option<Instant>,
    dirty: bool,
}

impl Flight {
    /// The number of the current request: an answer carries it back.
    pub(super) fn seq(&self) -> u64 {
        self.seq
    }

    pub(super) fn busy(&self) -> bool {
        self.since.is_some()
    }

    /// A request is wanted at `now`. `Some(seq)`: start it (nothing is in flight, or the one in flight stalled).
    /// `None`: one is in flight; it will say [`Finish::Again`] when it answers.
    pub(super) fn begin(&mut self, now: Instant) -> Option<u64> {
        match self.since {
            Some(since) if now.saturating_duration_since(since) < STALL => {
                self.dirty = true;
                None
            }
            _ => {
                self.seq += 1;
                self.since = Some(now);
                self.dirty = false;
                Some(self.seq)
            }
        }
    }

    /// The answer (or the failure to start) of request `seq`.
    pub(super) fn finish(&mut self, seq: u64) -> Finish {
        if seq != self.seq || self.since.is_none() {
            return Finish::Stale;
        }
        self.since = None;
        if std::mem::take(&mut self.dirty) {
            Finish::Again
        } else {
            Finish::Done
        }
    }

    /// Forgets the request in flight: its answer is stale, and the next ask starts at once.
    pub(super) fn reset(&mut self) {
        self.seq += 1;
        self.since = None;
        self.dirty = false;
    }
}

/// The handle to cancel `op` later, kept beside the flight that started it.
pub(super) fn canceller<T: RuntimeType + 'static>(op: &IAsyncOperation<T>) -> Option<IAsyncInfo> {
    op.cast().ok()
}

/// Cancels the requests given up on. A failure leaves nothing to undo: their answers are stale by number anyway.
pub(super) fn cancel_all(ops: &mut Vec<IAsyncInfo>) {
    for op in ops.drain(..) {
        let _ = op.Cancel();
    }
}

#[cfg(test)]
mod tests;
