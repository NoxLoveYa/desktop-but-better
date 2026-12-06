//! [`IntervalSwitch`]: `MinUpdateInterval` of a running session, switched between a fast and a slow value.
//!
//! Windows delivers a frame at most once per interval, on a free-running tick of about the interval (about 102 ms at
//! 100 ms), so a slow interval spares the handler the frames that show nothing new, and costs a change up to one tick.
//! Setting the interval back to the fast value releases a frame that is waiting at once (1 to 5 ms). The feed keeps the
//! slow value only for the quiet spell after a "same pixels" check and goes back to fast before it checks the frame
//! that the spell kept ([`Pace`](crate::backdrop::gate::Pace)).

use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Mutex,
};

use windows::Foundation::TimeSpan;

use super::{lock, CaptureSession};

/// Sets the interval (100 ns units) of the live session; true when the system took it.
pub type Setter = Box<dyn Fn(i64) -> bool + Send + Sync>;

/// The interval of one session, fast or slow. Every call is idempotent and cheap: the setter runs only when the value
/// changes. Callable from any thread (the pool thread, the recheck timer, the tracker's thread); the UI thread only
/// calls [`kick_deferred`](Self::kick_deferred), which never takes the lock nor calls the setter.
pub struct IntervalSwitch {
    fast: i64,
    slow: i64,
    /// Requests for the fast value that did not come from the feed's own logic ([`kick`](Self::kick),
    /// [`kick_deferred`](Self::kick_deferred)).
    kicks: AtomicU64,
    /// A [`kick_deferred`](Self::kick_deferred) asked for the fast value and nobody has set it yet.
    wanted: AtomicBool,
    inner: Mutex<Inner>,
}

struct Inner {
    /// `None` before the session exists and after it ended: nothing is set then.
    setter: Option<Setter>,
    /// The slow value is the one that is set now.
    slow_now: bool,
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
            kicks: AtomicU64::new(0),
            wanted: AtomicBool::new(false),
            inner: Mutex::new(Inner {
                setter: None,
                slow_now: false,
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
        self.kicks.load(Ordering::SeqCst)
    }

    /// The slow value, unless a kick came after `since` (a [`kicks`](Self::kicks) value read before the check that asks
    /// for it): the check was made on a picture the owner has already replaced; a deferred kick is applied then, on this
    /// thread. True when the slow value is set.
    pub fn slow(&self, since: u64) -> bool {
        let mut inner = lock(&self.inner);
        if self.kicks() != since {
            self.apply_wanted(&mut inner);
            return false;
        }
        inner.apply(true, self.slow)
    }

    /// The fast value; a frame that Windows holds back is released at once.
    pub fn fast(&self) {
        let mut inner = lock(&self.inner);
        if inner.apply(false, self.fast) {
            self.wanted.store(false, Ordering::SeqCst);
        }
    }

    /// Something outside the feed's checks needs the next frame at once (a new region, a resume, a dropped frame): the
    /// fast value now, and a check that began before this call cannot bring the slow value back. Sets the interval on
    /// the calling thread, under the lock: never from the UI thread (see [`kick_deferred`](Self::kick_deferred)).
    pub fn kick(&self) {
        let mut inner = lock(&self.inner);
        self.kicks.fetch_add(1, Ordering::SeqCst);
        if inner.apply(false, self.fast) {
            self.wanted.store(false, Ordering::SeqCst);
        }
    }

    /// As [`kick`](Self::kick), for a thread that must not block (the UI thread): only counts the kick and notes that
    /// the fast value is wanted. Whoever runs next on a pool thread sets it ([`apply_wanted`](Self::apply_wanted)): the
    /// next frame, the recheck timer (the caller arms it right after this), or a check made stale by this kick.
    pub fn kick_deferred(&self) {
        self.kicks.fetch_add(1, Ordering::SeqCst);
        self.wanted.store(true, Ordering::SeqCst);
    }

    /// Sets the fast value when a [`kick_deferred`](Self::kick_deferred) asked for it and nobody has yet. Cheap (one
    /// atomic) when none did. A pool thread, never the UI thread.
    pub fn take_wanted(&self) {
        if self.wanted.load(Ordering::SeqCst) {
            let mut inner = lock(&self.inner);
            self.apply_wanted(&mut inner);
        }
    }

    /// With the lock held: the fast value for a deferred kick. A refused set leaves the request for the next caller.
    fn apply_wanted(&self, inner: &mut Inner) {
        if self.wanted.swap(false, Ordering::SeqCst) && !inner.apply(false, self.fast) {
            self.wanted.store(true, Ordering::SeqCst);
        }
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
