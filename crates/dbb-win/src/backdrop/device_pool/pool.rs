//! The parked side of the device pool: parked values with their time, the release thread, the event query of a park.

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

use super::{device_removed, AdapterKey};
use crate::backdrop::capture::{lock, D3d};

/// More parked devices than this are released at once: a shell has a bar or a dock per monitor.
pub(super) const MAX_PARKED: usize = 8;

/// Parked values by key, with the time they were parked.
pub(super) struct Pool<T> {
    pub(super) parked: Vec<(AdapterKey, T, Instant)>,
}

impl<T> Pool<T> {
    pub(super) const fn new() -> Self {
        Self { parked: Vec::new() }
    }

    /// The parked value of `key` that `usable` accepts (the others of that key are returned to be released).
    pub(super) fn take(
        &mut self,
        key: AdapterKey,
        usable: impl Fn(&T) -> bool,
    ) -> (Option<T>, Vec<T>) {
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
    pub(super) fn park(&mut self, key: AdapterKey, value: T, now: Instant) -> Option<T> {
        if self.parked.len() >= MAX_PARKED {
            return Some(value);
        }
        self.parked.push((key, value, now));
        None
    }

    /// When the value that has waited longest was parked.
    pub(super) fn oldest(&self) -> Option<Instant> {
        self.parked.iter().map(|(_, _, since)| *since).min()
    }

    /// Removes what was parked `ttl` or more before `now`.
    pub(super) fn expire(&mut self, now: Instant, ttl: Duration) -> Vec<T> {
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
pub(super) trait Device {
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
pub(super) struct Parked {
    pub(super) d3d: D3d,
    pub(super) done: ID3D11Query,
}

// SAFETY: see above.
unsafe impl Send for Parked {}

impl Device for Parked {
    fn removed(&self) -> bool {
        device_removed(&self.d3d)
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
pub(super) struct State<T> {
    pub(super) pool: Pool<T>,
    pub(super) reaper: bool,
}

/// The state and the condition the release thread sleeps on.
pub(super) struct Shared<T> {
    pub(super) state: Mutex<State<T>>,
    wake: Condvar,
}

impl<T> Shared<T> {
    pub(super) const fn new() -> Self {
        Self {
            state: Mutex::new(State {
                pool: Pool::new(),
                reaper: false,
            }),
            wake: Condvar::new(),
        }
    }
}

pub(super) static SHARED: Shared<Parked> = Shared::new();

/// The parked device of `key` that `usable` accepts, and the ones that were refused, to be released by the caller after
/// it let go of its locks.
pub(super) fn take_from<T: Device>(shared: &Shared<T>, key: AdapterKey) -> (Option<T>, Vec<T>) {
    lock(&shared.state).pool.take(key, usable)
}

/// Clears the context, ends an event query on it and flushes, so the flush submits the query (`take` asks without
/// flushing). Direct3D 11 destroys a released resource only when its context runs again.
pub(super) fn end_queue(d3d: &D3d) -> Option<ID3D11Query> {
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

pub(super) fn park_into<T: Device + Send + 'static>(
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
