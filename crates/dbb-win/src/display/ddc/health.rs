//! The pure rules of a DDC worker: percent against the monitor's raw range, and what the failures of reads and writes
//! lead to (`docs/display-item.md` 4.3 and 9).

use std::time::Duration;

/// Reads of VCP 0x10 tried before a monitor counts as `Unsupported`.
pub(super) const READ_TRIES: u32 = 2;
/// The pause between two read tries [U: tune].
pub(super) const READ_RETRY_GAP: Duration = Duration::from_millis(50);
/// Failed commands in a row that make a monitor `NotResponding`.
pub(super) const WRITE_FAILS_MAX: u32 = 3;

/// The raw value the monitor takes for `percent` of its range (`0..=max`), rounded to the nearest.
pub(super) fn to_raw(percent: u8, max: u32) -> u32 {
    let percent = u64::from(percent.min(100));
    ((percent * u64::from(max) + 50) / 100) as u32
}

/// The percent a raw `current` is of `max`, rounded to the nearest. A `current` above `max` (some monitors report it)
/// counts as `max`. `None` when `max` is 0: the monitor has no range to set.
pub(super) fn to_percent(current: u32, max: u32) -> Option<u8> {
    if max == 0 {
        return None;
    }
    let current = u64::from(current.min(max));
    Some(((current * 100 + u64::from(max) / 2) / u64::from(max)) as u8)
}

/// What to do after a failed command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WriteFailed {
    /// Send again (the newest wanted value, or this one when nothing newer came): once per command.
    Retry,
    /// Keep the state; the next wanted value is sent as usual.
    Continue,
    /// Three failed commands in a row: no more writes to this monitor until the next open.
    NotResponding,
}

/// The write failure counting of one monitor.
#[derive(Debug, Default)]
pub(super) struct Health {
    fails: u32,
    /// The command that failed last was already sent again once.
    retried: bool,
}

impl Health {
    /// A new open: the counting starts again.
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(super) fn write_ok(&mut self) {
        self.reset();
    }

    pub(super) fn write_failed(&mut self) -> WriteFailed {
        self.fails += 1;
        if self.fails >= WRITE_FAILS_MAX {
            WriteFailed::NotResponding
        } else if self.retried {
            self.retried = false;
            WriteFailed::Continue
        } else {
            self.retried = true;
            WriteFailed::Retry
        }
    }
}

#[cfg(test)]
mod tests;
