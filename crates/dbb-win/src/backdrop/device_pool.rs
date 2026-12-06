//! The capture devices that no mirror holds: parked for the next mirror, released after a while.
//!
//! Why they are kept. The display driver leaks two kernel handles (a mutant and a section, named `{GUID}_v<n>`) and a
//! little GPU memory (about 0.28 MB) for every D3D11 device that ever made a shared NT-handle texture, and does not give
//! them back when the device is released (measured with a device per mirror: +2 handles and +0.28 MB per start of the
//! refraction mode, linear over 60 mode switches; a single device that makes any number of shared textures leaks them
//! once). A mirror that is stopped and started again, as a switch of the glass mode does, takes the device of the one
//! before from here, so the devices made are as many as the mirrors that ran at the same time. A very fast toggle
//! while a start still runs finds the pool empty and makes a new device (+2 handles); that is rare and bounded.
//!
//! One mirror holds a device at a time: two rings on one immediate context would order each other's `Wait` / `Signal`
//! on one GPU queue. A parked device is flushed first (Direct3D 11 destroys a released resource only when its context
//! runs again) and costs its driver thread's wake-ups while it waits, so it is released when [`KEEP`] has passed without
//! a mirror taking it.
//!
//! A parked device is handed out only when it is alive and its queue is idle: the context may hold a `Wait` of the old
//! ring for a fence value that the glass device never signals (after a glass device loss and rebuild), and a mirror on
//! such a device would freeze every bar that uses it. [`park`] ends an event query after the flush; [`take`] asks it
//! without waiting and releases a device whose query is not done, as it does a removed one.

use std::{
    ffi::c_void,
    ptr,
    sync::{Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

use windows::{
    core::Interface,
    Win32::{
        Foundation::S_OK,
        Graphics::Direct3D11::{
            ID3D11Query, D3D11_ASYNC_GETDATA_DONOTFLUSH, D3D11_QUERY_DESC, D3D11_QUERY_EVENT,
        },
    },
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

/// What the pool asks of a device before it hands it out.
trait Device {
    /// The driver removed or reset it.
    fn removed(&self) -> bool;
    /// Its queue has run everything submitted up to the park (no `Wait` stuck in it). Never waits.
    fn idle(&self) -> bool;
}

/// A device that a mirror can start on.
fn usable<T: Device>(device: &T) -> bool {
    !device.removed() && device.idle()
}

/// A parked device and the event query that ended its queue when it was parked. SAFETY of `Send`: the device is created
/// multithread protected and nobody uses a parked one.
struct Parked {
    d3d: D3d,
    done: ID3D11Query,
}

// SAFETY: see above.
unsafe impl Send for Parked {}

impl Device for Parked {
    fn removed(&self) -> bool {
        // SAFETY: a plain call on a live device; a removed device reports why.
        unsafe { self.d3d.device.GetDeviceRemovedReason() }.is_err()
    }

    fn idle(&self) -> bool {
        let ctx = &self.d3d.context;
        // SAFETY: the raw call keeps `S_FALSE` (not done yet), which the wrapper turns into `Ok` like `S_OK`; an event
        // query has no data (size 0, null pointer), and the flag makes the call return at once without a flush.
        let hr = unsafe {
            (Interface::vtable(ctx).GetData)(
                Interface::as_raw(ctx),
                self.done.as_raw(),
                ptr::null_mut::<c_void>(),
                0,
                D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32,
            )
        };
        hr == S_OK
    }
}

/// The pool and whether the thread that releases its devices runs.
struct State<T> {
    pool: Pool<T>,
    reaper: bool,
}

/// The state and the condition the release thread sleeps on.
struct Shared<T> {
    state: Mutex<State<T>>,
    wake: Condvar,
}

impl<T> Shared<T> {
    const fn new() -> Self {
        Self {
            state: Mutex::new(State {
                pool: Pool::new(),
                reaper: false,
            }),
            wake: Condvar::new(),
        }
    }
}

static SHARED: Shared<Parked> = Shared::new();

/// A parked device of the adapter `key`, if a live one with an idle queue is parked. A device that the driver removed
/// (a reset) or whose queue is stuck is released.
pub fn take(key: AdapterKey) -> Option<D3d> {
    take_from(&SHARED, key).map(|p| p.d3d)
}

fn take_from<T: Device>(shared: &Shared<T>, key: AdapterKey) -> Option<T> {
    let (found, rejected) = lock(&shared.state).pool.take(key, usable);
    // Releasing a device takes the driver a moment: not under the lock.
    drop(rejected);
    found
}

/// Parks `d3d` for the next mirror and releases it after [`KEEP`] if none took it. The caller dropped the ring made on
/// it first; a frame that the glass still holds may keep that ring alive after the park, which is harmless (nothing
/// writes it again).
pub fn park(key: AdapterKey, d3d: D3d) {
    let Some(done) = end_queue(&d3d) else {
        // Without the query the queue cannot be checked: release the device.
        log::warn!("device pool: cannot make an event query; the capture device is released");
        return;
    };
    park_into(&SHARED, KEEP, key, Parked { d3d, done }, Instant::now());
}

/// Clears the context, ends an event query on it and flushes, so the flush submits the query (`take` asks without
/// flushing). Direct3D 11 destroys a released resource only when its context runs again.
fn end_queue(d3d: &D3d) -> Option<ID3D11Query> {
    let desc = D3D11_QUERY_DESC {
        Query: D3D11_QUERY_EVENT,
        MiscFlags: 0,
    };
    let mut query = None;
    // SAFETY: plain calls on a live, multithread protected device and context.
    unsafe {
        d3d.context.ClearState();
        d3d.device.CreateQuery(&desc, Some(&mut query)).ok()?;
        let query = query?;
        d3d.context.End(&query);
        d3d.context.Flush();
        Some(query)
    }
}

fn park_into<T: Device + Send + 'static>(
    shared: &'static Shared<T>,
    keep: Duration,
    key: AdapterKey,
    value: T,
    now: Instant,
) {
    if value.removed() {
        return;
    }
    let mut state = lock(&shared.state);
    if let Some(extra) = state.pool.park(key, value, now) {
        drop(state);
        drop(extra);
        return;
    }
    if state.reaper {
        return;
    }
    // One thread for all parked devices, asleep until the oldest one is due, ended when none is parked: no timer.
    state.reaper = true;
    if let Err(e) = thread::Builder::new()
        .name("dbb-device-pool".into())
        .spawn(move || reap(shared, keep))
    {
        // Nothing would ever release them: release them now.
        log::warn!("device pool: cannot start the release thread ({e}); the capture devices are released at once");
        state.reaper = false;
        let gone = state.pool.expire(now + keep, keep);
        drop(state);
        drop(gone);
    }
}

/// The release thread: sleeps until the oldest parked device is `keep` old, releases what is, ends when none is left.
fn reap<T>(shared: &Shared<T>, keep: Duration) {
    let mut state = lock(&shared.state);
    loop {
        let gone = state.pool.expire(Instant::now(), keep);
        if !gone.is_empty() {
            // Releasing a device takes the driver a moment: not under the lock.
            drop(state);
            drop(gone);
            state = lock(&shared.state);
        }
        match state.pool.oldest() {
            None => {
                state.reaper = false;
                return;
            }
            Some(since) => {
                let wait = (since + keep).saturating_duration_since(Instant::now());
                state = shared
                    .wake
                    .wait_timeout(state, wait)
                    .unwrap_or_else(|p| p.into_inner())
                    .0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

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
        assert!(pool
            .expire(t0 + KEEP - Duration::from_millis(1), KEEP)
            .is_empty());
        assert_eq!(pool.expire(t0 + KEEP, KEEP), vec![1]);
        assert_eq!(
            pool.expire(t0 + KEEP + Duration::from_secs(30), KEEP),
            vec![2]
        );
        assert!(pool.parked.is_empty());
        assert_eq!(pool.oldest(), None);
        pool.park(A, 3, t0 + Duration::from_secs(5));
        pool.park(A, 4, t0 + Duration::from_secs(2));
        assert_eq!(pool.oldest(), Some(t0 + Duration::from_secs(2)));
    }

    /// A device that counts its releases.
    struct Fake {
        removed: bool,
        idle: bool,
        released: Arc<AtomicUsize>,
    }

    impl Fake {
        fn new(removed: bool, idle: bool, released: &Arc<AtomicUsize>) -> Self {
            Self {
                removed,
                idle,
                released: released.clone(),
            }
        }
    }

    impl Device for Fake {
        fn removed(&self) -> bool {
            self.removed
        }
        fn idle(&self) -> bool {
            self.idle
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            self.released.fetch_add(1, Ordering::SeqCst);
        }
    }

    const LONG: Duration = Duration::from_secs(3600);

    #[test]
    fn a_removed_or_unfinished_device_is_released_instead_of_handed_out() {
        static SHARED: Shared<Fake> = Shared::new();
        let released = Arc::new(AtomicUsize::new(0));
        let now = Instant::now();
        // Parked while removed: released at once, never pooled.
        park_into(&SHARED, LONG, A, Fake::new(true, true, &released), now);
        assert_eq!(released.load(Ordering::SeqCst), 1);
        assert!(lock(&SHARED.state).pool.parked.is_empty());
        // A stuck queue is refused by `take` and released; the idle one parked after it is handed out.
        park_into(&SHARED, LONG, A, Fake::new(false, false, &released), now);
        park_into(&SHARED, LONG, A, Fake::new(false, true, &released), now);
        park_into(&SHARED, LONG, A, Fake::new(true, true, &released), now);
        assert_eq!(
            released.load(Ordering::SeqCst),
            2,
            "the removed one was refused at the park"
        );
        let got = take_from(&SHARED, A).expect("the idle live device is found");
        assert!(got.idle && !got.removed);
        assert_eq!(
            released.load(Ordering::SeqCst),
            3,
            "the stuck one was released by the take"
        );
        assert!(take_from(&SHARED, A).is_none());
        drop(got);
    }

    #[test]
    fn the_release_thread_empties_the_pool_ends_and_may_start_again() {
        static SHARED: Shared<Fake> = Shared::new();
        let released = Arc::new(AtomicUsize::new(0));
        let keep = Duration::from_millis(20);
        for round in 1..=2 {
            park_into(
                &SHARED,
                keep,
                A,
                Fake::new(false, true, &released),
                Instant::now(),
            );
            park_into(
                &SHARED,
                keep,
                B,
                Fake::new(false, true, &released),
                Instant::now(),
            );
            assert_eq!(released.load(Ordering::SeqCst), (round - 1) * 2);
            let deadline = Instant::now() + Duration::from_secs(10);
            while lock(&SHARED.state).reaper {
                assert!(Instant::now() < deadline, "the release thread did not end");
                thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(
                released.load(Ordering::SeqCst),
                round * 2,
                "both devices were released"
            );
            assert!(lock(&SHARED.state).pool.parked.is_empty());
        }
    }
}
