//! [`Pace`]: the quiet spell of the recheck ([`Recheck`]) together with the capture interval that follows it
//! ([`IntervalSwitch`]). Pure bookkeeping; the feed does the timer, the pixels and the session.
//!
//! After a check said "same pixels" at `q`, any change inside `(q, q + recheck)` is published at `q + recheck` anyway
//! (the frames in between are dropped unchecked and only the newest is kept), so the capture need not deliver them: the
//! interval goes to the recheck interval, and Windows delivers about one frame per tick instead of one per change.
//!
//! * At `q + recheck` the interval goes back to fast **first**, which releases a frame that Windows holds at once, and
//!   then the kept frame is checked as before. If that check says "same" again, the interval is slow for the next spell.
//!   Nothing kept (silence) leaves it fast: with nothing changing Windows delivers no frame, so fast costs nothing, and
//!   the first change after the silence arrives at once.
//! * A check that says "changed" (or has nothing to compare) is fast at once.
//! * Whoever replaces what the glass shows ([`IntervalSwitch::kick`]: a new region, a resume, a dropped frame) makes it
//!   fast at once, and a check that began before cannot bring the slow value back.
//!
//! Without a switch it is a [`Recheck`] and nothing else: the timer is armed only for a kept frame.

use std::sync::Arc;

use super::{Due, Recheck};
use crate::backdrop::capture::IntervalSwitch;

/// A [`Recheck`] and the interval switch of the session it belongs to.
pub struct Pace<T> {
    recheck: Recheck<T>,
    switch: Option<Arc<IntervalSwitch>>,
    /// [`IntervalSwitch::kicks`] when the handling of the frame in hand began.
    since: u64,
}

impl<T> Pace<T> {
    /// With `switch`, the interval follows the quiet spell; without, only frames are kept and rechecked.
    pub fn new(switch: Option<Arc<IntervalSwitch>>) -> Self {
        Self {
            recheck: Recheck::default(),
            switch,
            since: 0,
        }
    }

    /// The handling of a frame begins: a kick from now on is newer than the check that follows. A kick the UI thread left
    /// for a pool thread ([`IntervalSwitch::kick_deferred`]) is applied first.
    pub fn begin(&mut self) {
        if let Some(switch) = &self.switch {
            switch.take_wanted();
            self.since = switch.kicks();
        }
    }

    /// [`Recheck::on_skip`].
    pub fn on_skip(&mut self, frame: T, deadline: i64, now: i64) -> Option<i64> {
        self.recheck.on_skip(frame, deadline, now)
    }

    /// [`Recheck::on_frame`].
    pub fn on_frame(&mut self) -> bool {
        self.recheck.on_frame()
    }

    /// A frame is kept.
    pub fn is_held(&self) -> bool {
        self.recheck.is_held()
    }

    /// A check said "same pixels" and the quiet spell ends at `deadline`: the interval goes slow and the timer is armed
    /// for the end, kept frame or not. Returns the delay to arm the timer for ([`Recheck::on_quiet`]). `None` without a
    /// switch, or when a kick made the check stale (then the interval stays fast and no timer is needed).
    pub fn on_same(&mut self, deadline: i64, now: i64) -> Option<i64> {
        let switch = self.switch.as_ref()?;
        if !switch.slow(self.since) {
            return None;
        }
        self.recheck.on_quiet(deadline, now)
    }

    /// A check said "changed", or had nothing to compare: every frame at full rate.
    pub fn on_changed(&mut self) {
        if let Some(switch) = &self.switch {
            switch.fast();
        }
    }

    /// [`Recheck::on_deadline`], and when the spell is over ([`Due::Check`] or [`Due::Elapsed`]) the interval goes back
    /// to fast before the caller checks the kept frame.
    pub fn on_deadline(&mut self, now: i64) -> Due<T> {
        let due = self.recheck.on_deadline(now);
        if matches!(due, Due::Check(_) | Due::Elapsed) {
            self.on_changed();
        }
        due
    }
}

#[cfg(test)]
mod tests;
