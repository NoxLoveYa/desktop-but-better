//! The capture devices that no mirror holds: parked for the next mirror, released after a while.
//!
//! Why they are kept. The display driver leaks two kernel handles (a mutant and a section, named `{GUID}_v<n>`) and a
//! little GPU memory (about 0.28 MB) for every D3D11 device that ever made a shared NT-handle texture, and does not give
//! them back when the device is released (measured with a device per mirror: +2 handles and +0.28 MB per start of the
//! refraction mode, linear over 60 mode switches; a single device that makes any number of shared textures leaks them
//! once). A mirror that is stopped and started again, as a switch of the glass mode does, takes the device of the one
//! before from here, so the devices made are as many as the mirrors that ran at the same time.
//!
//! One mirror holds a device at a time: two rings on one immediate context would order each other's `Wait` / `Signal`
//! on one GPU queue. A parked device is flushed first (Direct3D 11 destroys a released resource only when its context
//! runs again) and costs its driver thread's wake-ups while it waits, so it is released when [`KEEP`] has passed without
//! a mirror taking it.

use std::{
    sync::{Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

use super::capture::{lock, D3d};

/// How long a parked device waits for the next mirror.
pub const KEEP: Duration = Duration::from_secs(60);

/// More parked devices than this are released at once: a shell has a bar or a dock per monitor.
const MAX_PARKED: usize = 8;

/// The identity of an adapter (`LUID` low and high part): a device serves only its own.
pub type AdapterKey = (u32, i32);

/// Parked values by key, with the time they were parked.
struct Pool<T> {
    parked: Vec<(AdapterKey, T, Instant)>,
}

impl<T> Pool<T> {
    const fn new() -> Self {
        Self { parked: Vec::new() }
    }

    /// The parked value of `key` that `usable` accepts (the others of that key are returned to be released).
    fn take(&mut self, key: AdapterKey, usable: impl Fn(&T) -> bool) -> (Option<T>, Vec<T>) {
        let mut rejected = Vec::new();
        while let Some(at) = self.parked.iter().position(|(k, ..)| *k == key) {
            let (_, value, _) = self.parked.swap_remove(at);
            if usable(&value) {
                return (Some(value), rejected);
            }
            rejected.push(value);
        }
        (None, rejected)
    }

    /// Parks `value` at `now`; what does not fit is returned to be released.
    fn park(&mut self, key: AdapterKey, value: T, now: Instant) -> Option<T> {
        if self.parked.len() >= MAX_PARKED {
            return Some(value);
        }
        self.parked.push((key, value, now));
        None
    }

    /// When the value that has waited longest was parked.
    fn oldest(&self) -> Option<Instant> {
        self.parked.iter().map(|(_, _, since)| *since).min()
    }

    /// Removes what was parked `ttl` or more before `now`.
    fn expire(&mut self, now: Instant, ttl: Duration) -> Vec<T> {
        let mut gone = Vec::new();
        let mut at = 0;
        while at < self.parked.len() {
            if now.saturating_duration_since(self.parked[at].2) >= ttl {
                gone.push(self.parked.swap_remove(at).1);
            } else {
                at += 1;
            }
        }
        gone
    }
}

/// A parked device. SAFETY of `Send`: the device is created multithread protected and nobody uses a parked one.
struct Parked(D3d);

// SAFETY: see above.
unsafe impl Send for Parked {}

/// The pool and whether the thread that releases its devices runs.
struct State {
    pool: Pool<Parked>,
    reaper: bool,
}

static STATE: Mutex<State> = Mutex::new(State { pool: Pool::new(), reaper: false });
static REAPER_WAIT: Condvar = Condvar::new();

/// A parked device of the adapter `key`, if a live one is parked. A device that the driver removed (a reset) is released.
pub fn take(key: AdapterKey) -> Option<D3d> {
    let (found, rejected) = lock(&STATE).pool.take(key, |p| {
        // SAFETY: a plain call on a live device; a removed device reports why.
        unsafe { p.0.device.GetDeviceRemovedReason() }.is_ok()
    });
    drop(rejected);
    found.map(|p| p.0)
}

/// Parks `d3d` for the next mirror and releases it after [`KEEP`] if none took it. The caller dropped the ring made on
/// it first.
pub fn park(key: AdapterKey, d3d: D3d) {
    // SAFETY: plain calls on a live, multithread protected context.
    unsafe {
        d3d.context.ClearState();
        d3d.context.Flush();
    }
    let mut state = lock(&STATE);
    if state.pool.park(key, Parked(d3d), Instant::now()).is_some() || state.reaper {
        return;
    }
    // One thread for all parked devices, asleep until the oldest one is due, ended when none is parked: no timer.
    state.reaper = true;
    if let Err(e) = thread::Builder::new().name("dbb-device-pool".into()).spawn(reap) {
        // Nothing would ever release them: release them now.
        log::warn!("device pool: cannot start the release thread ({e}); the capture devices are released at once");
        state.reaper = false;
        let gone = state.pool.expire(Instant::now() + KEEP, KEEP);
        drop(state);
        drop(gone);
    }
}

/// The release thread: sleeps until the oldest parked device is [`KEEP`] old, releases what is, ends when none is left.
fn reap() {
    let mut state = lock(&STATE);
    loop {
        let gone = state.pool.expire(Instant::now(), KEEP);
        if !gone.is_empty() {
            // Releasing a device takes the driver a moment: not under the lock.
            drop(state);
            drop(gone);
            state = lock(&STATE);
        }
        match state.pool.oldest() {
            None => {
                state.reaper = false;
                return;
            }
            Some(since) => {
                let wait = (since + KEEP).saturating_duration_since(Instant::now());
                state = REAPER_WAIT.wait_timeout(state, wait).unwrap_or_else(|p| p.into_inner()).0;
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    const A: AdapterKey = (1, 0);
    const B: AdapterKey = (2, 0);

    #[test]
    fn a_parked_value_is_taken_by_its_adapter_only_and_once() {
        let mut pool = Pool::new();
        let t0 = Instant::now();
        assert!(pool.park(A, 10, t0).is_none());
        assert_eq!(pool.take(B, |_| true), (None, vec![]));
        assert_eq!(pool.take(A, |_| true), (Some(10), vec![]));
        assert_eq!(pool.take(A, |_| true), (None, vec![]));
    }

    #[test]
    fn a_value_that_is_not_usable_is_given_back_to_be_released_and_the_next_is_tried() {
        let mut pool = Pool::new();
        let t0 = Instant::now();
        pool.park(A, 1, t0);
        pool.park(A, 2, t0);
        let (found, rejected) = pool.take(A, |v| *v == 2);
        assert_eq!(found, Some(2));
        assert_eq!(rejected, vec![1], "the value tried first was refused");
        assert_eq!(pool.take(A, |_| true), (None, vec![]));
    }

    #[test]
    fn only_so_many_values_are_parked() {
        let mut pool = Pool::new();
        let t0 = Instant::now();
        for i in 0..MAX_PARKED {
            assert!(pool.park(A, i, t0).is_none());
        }
        assert_eq!(pool.park(A, 99, t0), Some(99));
    }

    #[test]
    fn a_value_is_released_when_its_time_is_up_and_not_before() {
        let mut pool = Pool::new();
        let t0 = Instant::now();
        pool.park(A, 1, t0);
        pool.park(A, 2, t0 + Duration::from_secs(30));
        assert!(pool.expire(t0 + KEEP - Duration::from_millis(1), KEEP).is_empty());
        assert_eq!(pool.expire(t0 + KEEP, KEEP), vec![1]);
        assert_eq!(pool.expire(t0 + KEEP + Duration::from_secs(30), KEEP), vec![2]);
        assert!(pool.parked.is_empty());
        assert_eq!(pool.oldest(), None);
        pool.park(A, 3, t0 + Duration::from_secs(5));
        pool.park(A, 4, t0 + Duration::from_secs(2));
        assert_eq!(pool.oldest(), Some(t0 + Duration::from_secs(2)));
    }
}
