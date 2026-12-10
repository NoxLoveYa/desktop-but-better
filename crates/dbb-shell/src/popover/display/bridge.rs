//! What the app tells the display popover, and what the popover reads of the app (`docs/display-item.md` 5.4, 6.3, 7.3).
//!
//! The popover cannot drain `dbb_win::display::topology::take()` itself: the app reads every outcome first (an `Applied`
//! opens the confirmation, a `Reverted` ends the pending revert). The app then hands each outcome to [`forward`] and calls
//! `popup::external_changed`, and the open popover reads what it needs from here. Everything lives in one thread-local
//! (the UI thread's): the popover, the app's handlers and the tests all run there.
//!
//! The app calls, on the UI thread:
//!
//! * [`configure`] when the item starts (and again when it stops, with `None`s, to forget the notify and the panel);
//! * [`forward`] for each `Outcome` of `topology::take()`;
//! * [`set_revert_pending`] when its `PendingRevert` starts and ends.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dbb_win::display::{
    topology::{Modes, Outcome, Win32Error},
    wmi, Notify, TargetId, Topology,
};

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
    /// The mode that could not be set and why ("Windows could not switch to Extend (error 1610)").
    pub mode_error: Option<(Topology, Win32Error)>,
    /// Displays whose HDR write failed ("Could not switch HDR").
    pub hdr_failed: Vec<TargetId>,
}

#[derive(Default)]
struct Bridge {
    notify: Option<Notify>,
    wmi: Option<Arc<wmi::Shared>>,
    revert_pending: bool,
    /// The last `Validated` result: shown at once at the next open, replaced by the fresh one.
    modes: Option<Modes>,
    /// The last level read per `monitorDevicePath`, for this session (memory only): a monitor opens with it at once.
    cache: HashMap<String, u8>,
    news: News,
    hdr: HdrBusy,
}

thread_local! {
    static BRIDGE: RefCell<Bridge> = RefCell::new(Bridge::default());
}

fn with<T>(f: impl FnOnce(&mut Bridge) -> T) -> T {
    BRIDGE.with(|b| f(&mut b.borrow_mut()))
}

/// The item starts (`Some`) or stops (`None`). `notify` posts `WM_APP_DISPLAY`; the DDC workers and the colour
/// subscription call it from their threads. `wmi` is the panel's shared state, the one `wmi::Panel::open` gets in the
/// control worker; without it an internal display shows no brightness slider.
pub fn configure(notify: Option<Notify>, wmi: Option<Arc<wmi::Shared>>) {
    with(|b| {
        b.notify = notify;
        b.wmi = wmi;
    });
}

/// The app's `PendingRevert` started or ended: the mode rows of the popover are disabled while it runs.
pub fn set_revert_pending(pending: bool) {
    with(|b| b.revert_pending = pending);
}

/// One outcome of the control worker, after the app handled it: keeps what the popover shows (the modes that validate, a
/// failed switch, an HDR write that ended).
pub fn forward(outcome: &Outcome) {
    forward_at(outcome, Instant::now());
}

fn forward_at(outcome: &Outcome, now: Instant) {
    with(|b| match *outcome {
        Outcome::Validated(modes) => b.modes = Some(modes),
        Outcome::Applied {
            mode,
            result: Err(e),
        } => b.news.mode_error = Some((mode, e)),
        Outcome::Applied { .. } | Outcome::Reverted(_) => {}
        Outcome::Hdr { target, result, .. } => {
            b.hdr.finish(target, now);
            if result.is_err() {
                b.news.hdr_failed.push(target);
            }
        }
    });
}

// --- what the popover reads ---------------------------------------------------------------------------------------

pub(super) fn notify() -> Option<Notify> {
    with(|b| b.notify.clone())
}

pub(super) fn panel() -> Option<Arc<wmi::Shared>> {
    with(|b| b.wmi.clone())
}

pub(super) fn revert_pending() -> bool {
    with(|b| b.revert_pending)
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

/// The failures since the last call.
pub(super) fn take_news() -> News {
    with(|b| std::mem::take(&mut b.news))
}

pub(super) fn hdr_start(target: TargetId, now: Instant) {
    with(|b| b.hdr.start(target, now));
}

pub(super) fn hdr_failed_now(target: TargetId, now: Instant) {
    with(|b| {
        b.hdr.finish(target, now);
        b.news.hdr_failed.push(target);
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
