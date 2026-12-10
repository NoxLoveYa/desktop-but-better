//! When the settle timer of a stack's folder fires (`docs/dock-extras.md` 4.7), pure: a change restarts the quiet period
//! ([`SETTLE_MS`]), but never past [`MAX_WAIT_MS`] after the first change nobody has listed yet, so a download that writes
//! for minutes still refreshes the popover about once a second.

use std::time::{Duration, Instant};

/// Quiet time after the last change of the folder before one new listing.
pub const SETTLE_MS: u32 = 200;

/// The longest a listing waits after the first change it has not answered, however many changes follow.
pub const MAX_WAIT_MS: u32 = 1000;

/// The first change of the current burst.
#[derive(Debug, Default)]
pub(super) struct Settle {
    first: Option<Instant>,
}

impl Settle {
    /// A change at `now`: the milliseconds the timer is (re)started with. [`SETTLE_MS`], or what is left of
    /// [`MAX_WAIT_MS`] when that is shorter (at least 1).
    pub(super) fn changed(&mut self, now: Instant) -> u32 {
        let first = *self.first.get_or_insert(now);
        let waited = now.saturating_duration_since(first);
        let left = Duration::from_millis(u64::from(MAX_WAIT_MS)).saturating_sub(waited);
        let left_ms = u32::try_from(left.as_millis()).unwrap_or(u32::MAX);
        SETTLE_MS.min(left_ms).max(1)
    }

    /// The listing was asked for (or the popover ended): the next change starts a new burst.
    pub(super) fn clear(&mut self) {
        self.first = None;
    }
}

#[cfg(test)]
mod tests;
