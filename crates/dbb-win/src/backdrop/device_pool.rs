//! The capture device of each adapter: shared by every mirror that runs, parked for the next mirror when none holds it,
//! released after a while.
//!
//! One device per adapter. A device, its immediate context and its driver threads cost memory and wake-ups, and the
//! driver leaks handles for each one (below); the rings of all mirrors (bars, docks, popups) run on one. That needs no
//! ordering between rings: the writer never waits on the GPU for the glass queue (`share::ring` skips a slot whose
//! read has not run), it only copies and signals its own fence, so two rings on one immediate context cannot make a
//! cycle. [`take`] lends the live device of an adapter (a new holder), [`adopt`] registers a device that was just made,
//! [`park`] is a holder letting go: the last one parks the device.
//!
//! Why they are kept. The display driver leaks two kernel handles (a mutant and a section, named `{GUID}_v<n>`) and a
//! little GPU memory (about 0.28 MB) for every D3D11 device that ever made a shared NT-handle texture, and does not give
//! them back when the device is released (measured with a device per mirror: +2 handles and +0.28 MB per start of the
//! refraction mode, linear over 60 mode switches; a single device that makes any number of shared textures leaks them
//! once). A mirror that is stopped and started again, as a switch of the glass mode does, takes the device of the one
//! before from here, so the devices made are as many as the mirrors that ran at the same time. A very fast toggle
//! while a start still runs finds the pool empty and makes a new device (+2 handles); that is rare and bounded.
//!
//! A parked device is flushed first (Direct3D 11 destroys a released resource only when its context runs again) and
//! costs its driver thread's wake-ups while it waits, so it is released when [`KEEP`] has passed without a mirror
//! taking it.
//!
//! A parked device is handed out only when it is alive and its queue is idle: a context stuck behind work that never
//! finishes (a device loss and rebuild of the glass) would freeze every bar that uses it. [`park`] ends an event query
//! after the flush; [`take`] asks it without waiting and releases a device whose query is not done, as it does a
//! removed one. A live device that the driver removed is not lent again; its holders let it go as they stop.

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

/// A device that mirrors hold at the same time, and how many of them do.
struct Lent<H> {
    key: AdapterKey,
    device: H,
    holders: usize,
}

/// What the registry needs of a handle to a device.
trait Handle: Clone {
    /// Both handles are to the same device.
    fn same(&self, other: &Self) -> bool;
    /// The driver removed or reset it.
    fn removed(&self) -> bool;
}

/// The devices that mirrors hold now, by adapter.
struct Registry<H> {
    lent: Vec<Lent<H>>,
}

impl<H: Handle> Registry<H> {
    const fn new() -> Self {
        Self { lent: Vec::new() }
    }

    /// The live device of `key`, with one more holder; `None` when there is none, or only a removed one.
    fn lend(&mut self, key: AdapterKey) -> Option<H> {
        let lent = self
            .lent
            .iter_mut()
            .find(|l| l.key == key && !l.device.removed())?;
        lent.holders += 1;
        Some(lent.device.clone())
    }

    /// `device`, just made or taken from the pool, has its first holder.
    fn adopt(&mut self, key: AdapterKey, device: &H) {
        self.lent.push(Lent {
            key,
            device: device.clone(),
            holders: 1,
        });
    }

    /// A holder lets go of `device`. True when it was the last one (or the device is not registered): the caller parks
    /// or releases it.
    fn give_back(&mut self, device: &H) -> bool {
        let Some(at) = self.lent.iter().position(|l| l.device.same(device)) else {
            return true;
        };
        self.lent[at].holders -= 1;
        if self.lent[at].holders > 0 {
            return false;
        }
        self.lent.swap_remove(at);
        true
    }
}

/// A shared handle to a capture device. SAFETY of `Send`: the device is created multithread protected.
#[derive(Clone)]
struct Handle3d(D3d);

// SAFETY: see above.
unsafe impl Send for Handle3d {}

impl Handle for Handle3d {
    fn same(&self, other: &Self) -> bool {
        self.0.device.as_raw() == other.0.device.as_raw()
    }

    fn removed(&self) -> bool {
        device_removed(&self.0)
    }
}

fn device_removed(d3d: &D3d) -> bool {
    // SAFETY: a plain call on a live device; a removed device reports why.
    unsafe { d3d.device.GetDeviceRemovedReason() }.is_err()
}

static LENT: Mutex<Registry<Handle3d>> = Mutex::new(Registry::new());

/// The capture device of the adapter `key`, with a new holder: the live one that other mirrors hold, else a parked one
/// that is alive with an idle queue (a removed one, or one whose queue is stuck, is released). `None` when the caller
/// must make a device and [`adopt`] it. Every `take` or `adopt` is matched by one [`park`].
pub fn take(key: AdapterKey) -> Option<D3d> {
    let mut lent = lock(&LENT);
    if let Some(live) = lent.lend(key) {
        return Some(live.0);
    }
    let d3d = take_from(&SHARED, key)?.d3d;
    lent.adopt(key, &Handle3d(d3d.clone()));
    Some(d3d)
}

/// A device the caller just made for the adapter `key` is shared from now on, and the caller is its first holder.
pub fn adopt(key: AdapterKey, d3d: &D3d) {
    lock(&LENT).adopt(key, &Handle3d(d3d.clone()));
}

fn take_from<T: Device>(shared: &Shared<T>, key: AdapterKey) -> Option<T> {
    let (found, rejected) = lock(&shared.state).pool.take(key, usable);
    // Releasing a device takes the driver a moment: not under the lock.
    drop(rejected);
    found
}

/// A holder lets go of `d3d` (one [`take`] or [`adopt`]). While other mirrors hold it, nothing else happens. The last
/// one parks it for the next mirror, which releases it after [`KEEP`] if none took it. The caller dropped the ring made
/// on it first; a frame that the glass still holds may keep that ring alive after the park, which is harmless (nothing
/// writes it again).
pub fn park(key: AdapterKey, d3d: D3d) {
    if !lock(&LENT).give_back(&Handle3d(d3d.clone())) {
        return;
    }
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
mod tests;
