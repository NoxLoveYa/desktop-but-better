//! [`IntervalSwitch`]: `MinUpdateInterval` of a running session, switched between a fast and a slow value.
//!
//! Windows delivers a frame at most once per interval, on a free-running tick of about the interval (about 102 ms at
//! 100 ms), so a slow interval spares the handler the frames that show nothing new, and costs a change up to one tick.
//! Setting the interval back to the fast value releases a frame that is waiting at once (1 to 5 ms). The feed keeps the
//! slow value only for the quiet spell after a "same pixels" check and goes back to fast before it checks the frame
//! that the spell kept ([`Pace`](crate::backdrop::gate::Pace)).

use std::sync::Mutex;

use windows::Foundation::TimeSpan;

use super::{lock, CaptureSession};

/// Sets the interval (100 ns units) of the live session; true when the system took it.
pub type Setter = Box<dyn Fn(i64) -> bool + Send + Sync>;

/// The interval of one session, fast or slow. Every call is idempotent and cheap: the setter runs only when the value
/// changes. Callable from any thread (the pool thread, the recheck timer, the UI thread, the tracker's thread).
pub struct IntervalSwitch {
    fast: i64,
    slow: i64,
    inner: Mutex<Inner>,
}

struct Inner {
    /// `None` before the session exists and after it ended: nothing is set then.
    setter: Option<Setter>,
    /// The slow value is the one that is set now.
    slow_now: bool,
    /// Requests for the fast value that did not come from the feed's own logic ([`IntervalSwitch::kick`]).
    kicks: u64,
    /// Times the setter changed the interval.
    sets: u64,
}

impl Inner {
    /// Sets `slow` or fast unless it is set already. A refused set leaves the state as it was: the next call tries again.
    fn apply(&mut self, slow: bool, interval: i64) -> bool {
        if self.slow_now == slow {
            return true;
        }
        let Some(setter) = &self.setter else {
            return false;
        };
        if !setter(interval) {
            return false;
        }
        self.slow_now = slow;
        self.sets += 1;
        true
    }
}

impl IntervalSwitch {
    /// A switch between `fast` and `slow` (100 ns units); the session starts at `fast`.
    pub fn new(fast: i64, slow: i64) -> Self {
        Self {
            fast,
            slow,
            inner: Mutex::new(Inner {
                setter: None,
                slow_now: false,
                kicks: 0,
                sets: 0,
            }),
        }
    }

    /// The session is running: `setter` changes its interval.
    pub fn attach(&self, setter: Setter) {
        lock(&self.inner).setter = Some(setter);
    }

    /// The session ends: nothing is set from now on.
    pub fn detach(&self) {
        lock(&self.inner).setter = None;
    }

    /// How many [`kick`](Self::kick)s came so far; a handler reads it before it checks a frame and hands it to
    /// [`slow`](Self::slow).
    pub fn kicks(&self) -> u64 {
        lock(&self.inner).kicks
    }

    /// The slow value, unless a [`kick`](Self::kick) came after `since` (a [`kicks`](Self::kicks) value read before the
    /// check that asks for it): the check was made on a picture the owner has already replaced. True when the slow value
    /// is set.
    pub fn slow(&self, since: u64) -> bool {
        let mut inner = lock(&self.inner);
        inner.kicks == since && inner.apply(true, self.slow)
    }

    /// The fast value; a frame that Windows holds back is released at once.
    pub fn fast(&self) {
        lock(&self.inner).apply(false, self.fast);
    }

    /// Something outside the feed's checks needs the next frame at once (a new region, a resume, a dropped frame): the
    /// fast value now, and a check that began before this call cannot bring the slow value back.
    pub fn kick(&self) {
        let mut inner = lock(&self.inner);
        inner.kicks += 1;
        inner.apply(false, self.fast);
    }

    /// The slow value is set.
    pub fn is_slow(&self) -> bool {
        lock(&self.inner).slow_now
    }

    /// Times the interval was changed (a measurement).
    pub fn sets(&self) -> u64 {
        lock(&self.inner).sets
    }
}

impl CaptureSession {
    /// Sets `MinUpdateInterval` of the running session (100 ns units).
    pub fn set_min_update_interval(&self, interval_100ns: i64) -> super::Result<()> {
        self.session
            .SetMinUpdateInterval(TimeSpan {
                Duration: interval_100ns,
            })
            .map_err(super::win32("SetMinUpdateInterval"))
    }

    /// `MinUpdateInterval` of the session as the OS reports it (100 ns units).
    pub fn min_update_interval(&self) -> super::Result<i64> {
        self.session
            .MinUpdateInterval()
            .map(|t| t.Duration)
            .map_err(super::win32("MinUpdateInterval"))
    }

    /// A [`Setter`] for this session's interval, for an [`IntervalSwitch`]. It keeps the session object alive: detach
    /// the switch before the session is dropped.
    pub fn interval_setter(&self) -> Setter {
        let session = self.session.clone();
        Box::new(move |interval| {
            session
                .SetMinUpdateInterval(TimeSpan { Duration: interval })
                .is_ok()
        })
    }
}

#[cfg(test)]
mod tests;
