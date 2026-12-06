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
//!
//! A device the driver removes while mirrors hold it freezes every one of them with no sign (no frame, no error). Each
//! lent device has a watch (`ID3D11Device4::RegisterDeviceRemovedEvent`, an event waited for on the thread pool: nothing
//! runs while the device lives); when it fires, every holder's `SourceCounters::device_removed` is set and its owner is
//! woken, which treats it like a closed capture: option B, then a new start, which finds the removed device refused
//! and makes another.
//!
//! Mirrors that start together find nobody holding a device and each would make one (+2 leaked handles each): the
//! first one claims the make ([`Taken::Make`]), the others wait for its device and borrow it.

use std::{
    ffi::c_void,
    ptr,
    sync::{atomic::Ordering, Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

use windows::{
    core::Interface,
    Win32::{
        Foundation::S_OK,
        Graphics::Direct3D11::{
            ID3D11Device4, ID3D11Query, D3D11_ASYNC_GETDATA_DONOTFLUSH, D3D11_QUERY_DESC,
            D3D11_QUERY_EVENT,
        },
    },
};

use super::{
    capture::{lock, D3d},
    gate::PoolWait,
    source::{SourceCounters, Wake},
};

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

/// Which of the holders of a device a mirror is.
type HolderId = u64;

/// Who is told when a device is removed.
trait Notify: Clone {
    /// The driver removed or reset the device this holder runs on.
    fn device_removed(&self);
}

/// A device that mirrors hold at the same time, and the holders: each is told when the device is removed.
struct Lent<H, S> {
    key: AdapterKey,
    device: H,
    holders: Vec<(HolderId, S)>,
}

/// What the registry needs of a handle to a device.
trait Handle: Clone {
    /// Both handles are to the same device.
    fn same(&self, other: &Self) -> bool;
    /// The driver removed or reset it.
    fn removed(&self) -> bool;
}

/// The devices that mirrors hold now, by adapter, and the adapters a device is being made for.
struct Registry<H, S> {
    lent: Vec<Lent<H, S>>,
    /// A mirror is making the device of this adapter ([`Registry::claim`]): the ones that start with it wait for it.
    making: Vec<AdapterKey>,
    next_holder: HolderId,
}

impl<H: Handle, S: Notify> Registry<H, S> {
    const fn new() -> Self {
        Self {
            lent: Vec::new(),
            making: Vec::new(),
            next_holder: 1,
        }
    }

    fn new_holder(&mut self) -> HolderId {
        let id = self.next_holder;
        self.next_holder += 1;
        id
    }

    /// The live device of `key`, with one more holder (told by `sink` when the device is removed); `None` when there is
    /// none, or only a removed one.
    fn lend(&mut self, key: AdapterKey, sink: &S) -> Option<(H, HolderId)> {
        let at = self
            .lent
            .iter()
            .position(|l| l.key == key && !l.device.removed())?;
        let id = self.new_holder();
        let lent = &mut self.lent[at];
        lent.holders.push((id, sink.clone()));
        Some((lent.device.clone(), id))
    }

    /// `device`, just made or taken from the pool, has its first holder.
    fn adopt(&mut self, key: AdapterKey, device: &H, sink: S) -> HolderId {
        let id = self.new_holder();
        self.lent.push(Lent {
            key,
            device: device.clone(),
            holders: vec![(id, sink)],
        });
        id
    }

    /// The holder `holder` lets go of `device`. The registry's handle to it when it was the last one (the caller parks
    /// or releases it, outside the lock: dropping the handle ends the watch of the device), a handle of the caller's when
    /// the device is not registered. `None` while other holders remain.
    fn give_back(&mut self, device: &H, holder: HolderId) -> Option<H> {
        let Some(at) = self.lent.iter().position(|l| l.device.same(device)) else {
            return Some(device.clone());
        };
        let holders = &mut self.lent[at].holders;
        holders.retain(|(id, _)| *id != holder);
        if !holders.is_empty() {
            return None;
        }
        Some(self.lent.swap_remove(at).device)
    }

    /// The holders of the device `is` picks: the ones to tell that it was removed (outside the lock).
    fn holders_of(&self, is: impl Fn(&H) -> bool) -> Vec<S> {
        self.lent
            .iter()
            .filter(|l| is(&l.device))
            .flat_map(|l| l.holders.iter().map(|(_, sink)| sink.clone()))
            .collect()
    }

    /// The caller is to make the device of `key`: true unless another is making it already.
    fn claim(&mut self, key: AdapterKey) -> bool {
        if self.making.contains(&key) {
            return false;
        }
        self.making.push(key);
        true
    }

    /// The device of `key` is made (or the attempt failed): the claim ends.
    fn end_claim(&mut self, key: AdapterKey) {
        self.making.retain(|k| *k != key);
    }
}

/// What a start gets of the registry.
enum Claimed<H> {
    /// A device that is held already or came from the pool, with the new holder.
    Lent(H, HolderId),
    /// None: the caller makes it, and [`finish_making`]s (or [`abandon_making`]s). `claimed` is whether the make is the
    /// caller's claim; a start that waited out [`MAKE_WAIT`] makes a device of its own and leaves the claim of the start
    /// that is still making the other one alone.
    Make { claimed: bool },
    /// The start was cancelled while it waited: it makes nothing.
    Cancelled,
}

/// How long a start waits for another start that is making the same device before it makes its own.
const MAKE_WAIT: Duration = Duration::from_secs(10);

/// How often a start that waits for another one's device looks at its cancel flag. The wait is on the start's worker,
/// only while another start makes the device (the driver takes a fraction of a second), never on the UI thread.
const CANCEL_SLICE: Duration = Duration::from_millis(100);

/// The device of `key` for a new holder: one that is held (every mirror of an adapter shares one), else one `pooled`
/// takes from the pool, else the caller is to make it. Starts that run together find the first one making it and wait
/// for it (`made` is notified when it is done), so they borrow its device instead of each making one: the driver leaks
/// handles for every device that makes a shared texture. The wait ends after `patience` (the caller makes one of its
/// own) and, in slices of [`CANCEL_SLICE`], when `cancelled` says so.
fn lend_or_claim<H: Handle, S: Notify>(
    reg: &Mutex<Registry<H, S>>,
    made: &Condvar,
    key: AdapterKey,
    sink: &S,
    mut pooled: impl FnMut() -> Option<H>,
    cancelled: impl Fn() -> bool,
    patience: Duration,
) -> Claimed<H> {
    let give_up = Instant::now() + patience;
    let mut reg_guard = lock(reg);
    loop {
        if let Some((device, id)) = reg_guard.lend(key, sink) {
            return Claimed::Lent(device, id);
        }
        if let Some(device) = pooled() {
            let id = reg_guard.adopt(key, &device, sink.clone());
            return Claimed::Lent(device, id);
        }
        if reg_guard.claim(key) {
            return Claimed::Make { claimed: true };
        }
        let left = give_up.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Claimed::Make { claimed: false };
        }
        if cancelled() {
            return Claimed::Cancelled;
        }
        reg_guard = made
            .wait_timeout(reg_guard, left.min(CANCEL_SLICE))
            .unwrap_or_else(|p| p.into_inner())
            .0;
    }
}

/// The device the caller made for `key` ([`Claimed::Make`]) is shared from now on, and the caller is its first holder;
/// the starts waiting for it go on. The claim ends only when it was the caller's.
///
/// The watch of the device was made before the registration: a removal that fired in between found no holder, so the
/// state of the device is looked at now and the holder told when it is gone.
fn finish_making<H: Handle, S: Notify>(
    reg: &Mutex<Registry<H, S>>,
    made: &Condvar,
    key: AdapterKey,
    claimed: bool,
    device: &H,
    sink: S,
) -> HolderId {
    let mut reg = lock(reg);
    let id = reg.adopt(key, device, sink.clone());
    if claimed {
        reg.end_claim(key);
    }
    drop(reg);
    made.notify_all();
    if device.removed() {
        sink.device_removed();
    }
    id
}

/// The attempt to make the device of `key` failed: the next start makes it. Another start's claim stays when the failed
/// attempt was not the claim's.
fn abandon_making<H: Handle, S: Notify>(
    reg: &Mutex<Registry<H, S>>,
    made: &Condvar,
    key: AdapterKey,
    claimed: bool,
) {
    if claimed {
        lock(reg).end_claim(key);
        made.notify_all();
    }
}

/// The mirror that holds a device: told when the driver removes it. Its `SourceCounters` get the flag and its owner a
/// wake-up, which shows option B and restarts the mirror on a new device.
#[derive(Clone)]
pub struct Removal {
    counters: Arc<SourceCounters>,
    wake: Wake,
}

impl Removal {
    /// The holder with these counters and this wake-up.
    pub fn new(counters: Arc<SourceCounters>, wake: Wake) -> Self {
        Self { counters, wake }
    }
}

impl Notify for Removal {
    fn device_removed(&self) {
        self.counters.device_removed.store(true, Ordering::Release);
        self.wake.call();
    }
}

/// A shared handle to a capture device and, once it is registered, the watch that hears of its removal. SAFETY of
/// `Send`: the device is created multithread protected.
#[derive(Clone)]
struct Handle3d {
    d3d: D3d,
    /// Ends with the last handle to the device (the registry's, once the last holder let go).
    _watch: Option<Arc<RemovedWatch>>,
}

// SAFETY: see above.
unsafe impl Send for Handle3d {}

impl Handle3d {
    /// A handle that only identifies the device (no watch).
    fn plain(d3d: D3d) -> Self {
        Self { d3d, _watch: None }
    }

    /// A handle with a watch on the device's removal.
    fn watched(d3d: D3d) -> Self {
        let watch = RemovedWatch::new(&d3d).map(Arc::new);
        Self { d3d, _watch: watch }
    }

    fn raw(&self) -> isize {
        self.d3d.device.as_raw() as isize
    }
}

impl Handle for Handle3d {
    fn same(&self, other: &Self) -> bool {
        self.raw() == other.raw()
    }

    fn removed(&self) -> bool {
        device_removed(&self.d3d)
    }
}

/// `RegisterDeviceRemovedEvent` on a device: the event is waited for on the thread pool, which tells the holders of the
/// device. Nothing runs and nothing waits while the device lives.
struct RemovedWatch {
    device: ID3D11Device4,
    cookie: u32,
    /// Dropped after `drop` unregistered the event.
    _wait: PoolWait,
}

impl RemovedWatch {
    /// `None` when the device cannot report its removal (an old Windows) or the wait cannot be made: the device is then
    /// found removed only when it is lent or parked again.
    fn new(d3d: &D3d) -> Option<Self> {
        let device: ID3D11Device4 = d3d.device.cast().ok()?;
        let raw = d3d.device.as_raw() as isize;
        let wait = PoolWait::new(move || tell_holders(raw))
            .map_err(|e| log::debug!("device pool: no wait for a device removal: {e}"))
            .ok()?;
        let event = wait.handle().arm()?;
        // SAFETY: a plain call on a live device; the event lives with `wait`, which is dropped after the unregister.
        let cookie = unsafe { device.RegisterDeviceRemovedEvent(event) }
            .map_err(|e| log::debug!("device pool: RegisterDeviceRemovedEvent: {e}"))
            .ok()?;
        Some(Self {
            device,
            cookie,
            _wait: wait,
        })
    }
}

impl Drop for RemovedWatch {
    fn drop(&mut self) {
        // SAFETY: the cookie was returned by this device's `RegisterDeviceRemovedEvent` and is unregistered once.
        unsafe { self.device.UnregisterDeviceRemoved(self.cookie) };
    }
}

// SAFETY: the device is created multithread protected; the wait is `Send + Sync`.
unsafe impl Send for RemovedWatch {}
// SAFETY: as above.
unsafe impl Sync for RemovedWatch {}

/// The device `raw` was removed (a pool thread): its holders are flagged and woken.
fn tell_holders(raw: isize) {
    let holders = lock(&LENT).holders_of(|h| h.raw() == raw);
    for holder in holders {
        holder.device_removed();
    }
}

fn device_removed(d3d: &D3d) -> bool {
    // SAFETY: a plain call on a live device; a removed device reports why.
    unsafe { d3d.device.GetDeviceRemovedReason() }.is_err()
}

static LENT: Mutex<Registry<Handle3d, Removal>> = Mutex::new(Registry::new());

/// Notified when a device was made or its attempt failed ([`lend_or_claim`]).
static MADE: Condvar = Condvar::new();

/// A mirror's hold on the capture device of an adapter: its holder number in the registry. Give it back with [`park`];
/// one that is dropped is parked the same way.
pub struct Lease {
    key: AdapterKey,
    d3d: D3d,
    holder: HolderId,
    /// The hold was given back already.
    given_back: bool,
}

impl Lease {
    fn new(key: AdapterKey, d3d: D3d, holder: HolderId) -> Self {
        Self {
            key,
            d3d,
            holder,
            given_back: false,
        }
    }

    /// Lets go of the device, once: the last holder parks it.
    fn give_back(&mut self) {
        if !std::mem::replace(&mut self.given_back, true) {
            park_device(self.key, self.d3d.clone(), self.holder);
        }
    }

    /// The adapter the device is on.
    pub fn key(&self) -> AdapterKey {
        self.key
    }

    /// The device.
    pub fn d3d(&self) -> &D3d {
        &self.d3d
    }

    /// The driver removed or reset the device.
    pub fn is_removed(&self) -> bool {
        device_removed(&self.d3d)
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.give_back();
    }
}

/// What [`take`] found for a start.
pub enum Taken {
    /// The device, held now: another mirror's, or a parked one that is alive with an idle queue.
    Lease(Lease),
    /// There is none: the caller makes it and hands it to [`Making::adopt`] (starts that run together wait for it).
    Make(Making),
    /// The start was cancelled while it waited for another start's device: it makes nothing.
    Cancelled,
}

/// The duty to make the capture device of an adapter; ends with [`adopt`](Self::adopt) or when it is dropped (a failed
/// attempt: the next start makes it).
pub struct Making {
    key: AdapterKey,
    /// The make is the claim of the adapter ([`Claimed::Make`]): it ends with this duty. A start that waited out the
    /// cap has none, and must not end the claim of the start that is still making.
    claimed: bool,
    done: bool,
}

impl Making {
    /// `d3d`, the device the caller just made, is shared from now on, and the caller is its first holder.
    pub fn adopt(mut self, d3d: D3d, removal: &Removal) -> Lease {
        let handle = Handle3d::watched(d3d.clone());
        let holder = finish_making(
            &LENT,
            &MADE,
            self.key,
            self.claimed,
            &handle,
            removal.clone(),
        );
        self.done = true;
        Lease::new(self.key, d3d, holder)
    }
}

impl Drop for Making {
    fn drop(&mut self) {
        if !self.done {
            abandon_making::<Handle3d, Removal>(&LENT, &MADE, self.key, self.claimed);
        }
    }
}

/// The capture device of the adapter `key`, with a new holder that `removal` tells when the driver removes the device:
/// the live one that other mirrors hold, else a parked one that is alive with an idle queue (a removed one, or one whose
/// queue is stuck, is released), else the caller makes it ([`Taken::Make`]; a start that finds another making it waits
/// for that one's device, unless `cancelled` says the start is over: [`Taken::Cancelled`]). Every lease is matched by
/// one [`park`].
pub fn take(key: AdapterKey, removal: &Removal, cancelled: impl Fn() -> bool) -> Taken {
    // Devices the pool refused: released after the lock is gone.
    let mut rejected = Vec::new();
    let claimed = lend_or_claim(
        &LENT,
        &MADE,
        key,
        removal,
        || {
            let (found, mut refused) = take_from(&SHARED, key);
            rejected.append(&mut refused);
            found.map(|parked| Handle3d::watched(parked.d3d))
        },
        cancelled,
        MAKE_WAIT,
    );
    // Releasing a device takes the driver a moment: not under the lock.
    drop(rejected);
    match claimed {
        Claimed::Lent(handle, holder) => Taken::Lease(Lease::new(key, handle.d3d, holder)),
        Claimed::Make { claimed } => Taken::Make(Making {
            key,
            claimed,
            done: false,
        }),
        Claimed::Cancelled => Taken::Cancelled,
    }
}

/// The parked device of `key` that `usable` accepts, and the ones that were refused, to be released by the caller after
/// it let go of its locks.
fn take_from<T: Device>(shared: &Shared<T>, key: AdapterKey) -> (Option<T>, Vec<T>) {
    lock(&shared.state).pool.take(key, usable)
}

/// A holder lets go of its device (one [`take`] or [`Making::adopt`]). While other mirrors hold it, nothing else
/// happens. The last one parks it for the next mirror, which releases it after [`KEEP`] if none took it. The caller
/// dropped the ring made on it first; a frame that the glass still holds may keep that ring alive after the park, which
/// is harmless (nothing writes it again).
pub fn park(mut lease: Lease) {
    lease.give_back();
}

/// [`park`] of the hold `holder` on `d3d`.
fn park_device(key: AdapterKey, d3d: D3d, holder: HolderId) {
    let registered = lock(&LENT).give_back(&Handle3d::plain(d3d.clone()), holder);
    // Kept to the end: the watch of the device ends after the park, outside the lock.
    let Some(_registered) = registered else {
        return;
    };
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
