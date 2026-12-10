//! What the display popover keeps between two reads (`docs/display-item.md` 4.3, 5.4): the modes that validated at the
//! last open, the levels read per monitor, the HDR writes in flight, the failures to show once.
//!
//! The app hands the popover the worker's outcomes through `crate::display::take_outcomes` (and the one-time mode error
//! through `take_mode_error`); [`absorb`] folds them in. Everything lives in one thread-local (the UI thread's): the
//! popover and the tests all run there.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use dbb_win::display::{
    topology::{Modes, Outcome, Win32Error},
    TargetId,
};

use crate::display::ModeFailure;

/// How long after the worker reported an HDR write the popover still expects display changes (5.4).
pub const HDR_GRACE: Duration = Duration::from_secs(3);
/// An HDR write the worker never reported counts as in flight for this long, at most.
pub const HDR_IN_FLIGHT_MAX: Duration = Duration::from_secs(30);

/// One HDR write of ours: when it was sent and when the worker reported it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Write {
    target: TargetId,
    sent: Instant,
    done: Option<Instant>,
}

/// The HDR writes in flight or just done: what the popover's `expects_system_change` answers from (5.4).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HdrBusy {
    writes: Vec<Write>,
}

impl HdrBusy {
    /// A write for `target` was sent at `now` (it replaces an older one for the same target).
    pub fn start(&mut self, target: TargetId, now: Instant) {
        self.writes.retain(|w| w.target != target);
        self.writes.push(Write {
            target,
            sent: now,
            done: None,
        });
    }

    /// The worker reported the write for `target` at `now`.
    pub fn finish(&mut self, target: TargetId, now: Instant) {
        for w in self.writes.iter_mut().filter(|w| w.target == target) {
            w.done = Some(now);
        }
    }

    /// The write for `target` is not reported yet (and not hung: see [`HDR_IN_FLIGHT_MAX`]).
    pub fn in_flight(&self, target: TargetId, now: Instant) -> bool {
        self.writes
            .iter()
            .any(|w| w.target == target && w.done.is_none() && Self::young(w, now))
    }

    /// A write of ours is in flight, or was reported less than [`HDR_GRACE`] ago: the display changes that follow are ours.
    pub fn expects_change(&self, now: Instant) -> bool {
        self.writes.iter().any(|w| match w.done {
            None => Self::young(w, now),
            Some(at) => now.saturating_duration_since(at) < HDR_GRACE,
        })
    }

    fn young(w: &Write, now: Instant) -> bool {
        now.saturating_duration_since(w.sent) < HDR_IN_FLIGHT_MAX
    }
}

/// Failures to show once: the popover takes them when it reads ([`take_news`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct News {
    /// The mode change that did not work and why ("Windows could not switch to Extend (error 1610)").
    pub mode_error: Option<(ModeFailure, Win32Error)>,
    /// Displays whose HDR write failed ("Could not switch HDR").
    pub hdr_failed: Vec<TargetId>,
}

#[derive(Default)]
struct Bridge {
    /// The last `Validated` result: shown at once at the next open, replaced by the fresh one.
    modes: Option<Modes>,
    /// The last level read per `monitorDevicePath`, for this session (memory only): a monitor opens with it at once.
    cache: HashMap<String, u8>,
    hdr_failed: Vec<TargetId>,
    hdr: HdrBusy,
}

thread_local! {
    static BRIDGE: RefCell<Bridge> = RefCell::new(Bridge::default());
}

fn with<T>(f: impl FnOnce(&mut Bridge) -> T) -> T {
    BRIDGE.with(|b| f(&mut b.borrow_mut()))
}

/// One outcome the app took from the worker for the popover (`Validated` or `Hdr`; the others are the app's).
pub(super) fn absorb(outcome: &Outcome, now: Instant) {
    with(|b| match *outcome {
        Outcome::Validated(modes) => b.modes = Some(modes),
        Outcome::Hdr { target, result, .. } => {
            b.hdr.finish(target, now);
            if result.is_err() {
                b.hdr_failed.push(target);
            }
        }
        Outcome::Applied { .. } | Outcome::Reverted(_) => {}
    });
}

pub(super) fn modes() -> Option<Modes> {
    with(|b| b.modes)
}

pub(super) fn cached(path: &str) -> Option<u8> {
    with(|b| b.cache.get(path).copied())
}

pub(super) fn remember(path: &str, percent: u8) {
    with(|b| {
        b.cache.insert(path.to_string(), percent);
    });
}

/// The HDR failures since the last call (the mode error is the app's: `crate::display::take_mode_error`).
pub(super) fn take_hdr_failed() -> Vec<TargetId> {
    with(|b| std::mem::take(&mut b.hdr_failed))
}

pub(super) fn hdr_start(target: TargetId, now: Instant) {
    with(|b| b.hdr.start(target, now));
}

pub(super) fn hdr_failed_now(target: TargetId, now: Instant) {
    with(|b| {
        b.hdr.finish(target, now);
        b.hdr_failed.push(target);
    });
}

pub(super) fn hdr_in_flight(target: TargetId, now: Instant) -> bool {
    with(|b| b.hdr.in_flight(target, now))
}

pub(super) fn hdr_expects_change(now: Instant) -> bool {
    with(|b| b.hdr.expects_change(now))
}

#[cfg(test)]
mod tests;
