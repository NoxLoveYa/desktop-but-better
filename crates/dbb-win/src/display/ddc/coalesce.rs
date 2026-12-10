//! The write coalescer of a DDC worker (`docs/display-item.md` 4.2): the latest wanted percent wins, and two commands
//! are never closer than [`MIN_GAP`]. Pure: the caller gives the clock, so the tests use a fake one.

use std::time::{Duration, Instant};

/// The least time from the end of one command to the start of the next [U: some monitors want 100 ms].
pub const MIN_GAP: Duration = Duration::from_millis(50);

/// What [`Coalescer::take`] says to do now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Take {
    /// Send this percent now, then call [`Coalescer::done`].
    Send(u8),
    /// A value waits but the gap since the last command is not over: look again at this instant.
    WaitUntil(Instant),
    /// Nothing waits.
    Idle,
}

#[derive(Debug, Default)]
pub(super) struct Coalescer {
    pending: Option<u8>,
    last_end: Option<Instant>,
}

impl Coalescer {
    /// A newer wanted percent replaces the one that waits.
    pub(super) fn offer(&mut self, percent: u8) {
        self.pending = Some(percent);
    }

    pub(super) fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn take(&mut self, now: Instant) -> Take {
        let Some(percent) = self.pending else {
            return Take::Idle;
        };
        if let Some(end) = self.last_end {
            let ready = end + MIN_GAP;
            if now < ready {
                return Take::WaitUntil(ready);
            }
        }
        self.pending = None;
        Take::Send(percent)
    }

    /// A command ended (done or failed) at `now`.
    pub(super) fn done(&mut self, now: Instant) {
        self.last_end = Some(now);
    }

    /// Drops the waiting value (writes are off for this monitor).
    pub(super) fn clear(&mut self) {
        self.pending = None;
    }
}

#[cfg(test)]
mod tests;
