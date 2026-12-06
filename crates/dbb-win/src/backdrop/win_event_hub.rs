//! One `SetWinEventHook` thread for every tracker of the process.
//!
//! The system calls a hook thread for every window event of the desktop (hundreds a second on a busy one: the
//! pointer's location events alone), whoever listens, and each source's tracker used to have a hook thread of its own:
//! N sources cost N times as much. Here the hooks belong to one *hub* thread. It filters an event once (a window
//! object, a known kind, a top-level window) and posts the survivors, as thread messages, to the threads that
//! subscribed ([`WinEventWatcher`](super::win_events::WinEventWatcher) with
//! [`Scope::Shared`](super::win_events::Scope::Shared)); each subscriber keeps its own window set, region and
//! thumbnails and only its event intake is shared.
//!
//! * **Hooks follow the subscribers.** They are on while at least one subscriber is *active* and off when none is: a
//!   subscriber that suspends (a parked or one-pixel mirror, a fullscreen app) does not count, and the hub thread then
//!   sleeps in `GetMessageW` with nothing to wake it. A change is a message to the hub thread, which makes the hooks
//!   match the registry (it reads the state, so messages that arrive together or late do no harm).
//! * **A new subscriber waits** until the hooks are in (the tracker is made on a worker, not the UI thread) and
//!   gets the error when they cannot be made (the first install may take longer than a later one); a later change of
//!   activity never waits. A hub whose last install failed tries again at the next change that wants the hooks.
//! * **Own process.** A subscriber that leaves the windows of a process out is not woken for them; the process of a
//!   window is asked once per event.
//! * **Order and loss.** A subscriber is in the hearing before its first window list is made, so an event after the
//!   list is queued on its thread. The registry lock is held while the hub posts, so a subscriber that leaves is not
//!   posted to afterwards (a thread id may be reused once its thread is gone); an event already in a queue is dropped
//!   with the thread, or by the handler's pause.
//! * **Resync.** Events are lost while the hooks are off (every subscriber suspended) and while a subscriber's queue
//!   is full. Once the hub has put its hooks in, it posts [`Event::Resync`](super::win_events::Event::Resync) to every
//!   active subscriber (a paused tracker ignores it, so it cannot undo a suspension); a subscriber with more than
//!   [`QUEUE_CAP`] events waiting does not get more location events, and gets one `Resync` itself when its queue has
//!   drained. A message that could not be posted is counted in
//!   [`EventStats::failed_posts`](super::win_events::EventStats::failed_posts) and also ends in a `Resync`.
//!
//! The hub thread lives from the first subscription to the end of the process (asleep, it costs a stack that is
//! reserved and not committed); [`EventHub::start`] makes private hubs, which end when dropped, for tests.

use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc, Arc, Condvar, Mutex, MutexGuard,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    System::Threading::GetCurrentThreadId,
    UI::{
        Accessibility::{SetWinEventHook, HWINEVENTHOOK},
        WindowsAndMessaging::{
            DispatchMessageW, GetMessageW, PeekMessageW, PostThreadMessageW, TranslateMessage, MSG,
            PM_NOREMOVE, WM_APP, WM_QUIT,
        },
    },
};

use super::{
    error::{BackdropError, Result},
    win_events::{
        classify, count_callback, unhook_all, EventStats, Kind, ALL_RANGES, WINEVENT_OUTOFCONTEXT,
        WM_RESYNC,
    },
    windows_set::window_process,
};
use crate::clock::qpc_100ns;

/// Message that tells the hub thread to make the hooks match the registry.
const WM_SYNC: u32 = WM_APP + 9;
/// How long a subscriber waits for the hook install that was the first of the process: the first thread of a process
/// loads the accessibility DLLs (it runs on a worker).
const FIRST_SYNC_TIMEOUT: Duration = Duration::from_secs(20);
/// How long a subscriber waits for a later pass.
const SYNC_TIMEOUT: Duration = Duration::from_secs(5);
/// Window events that may wait in one subscriber's queue (the system's limit is 10,000 messages per thread, shared with
/// the commands of the UI thread): above it, location events are not posted.
const QUEUE_CAP: u32 = 512;
/// A subscriber that dropped events asks for a resync once no more than this many are waiting.
const RESYNC_BELOW: u32 = 32;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// How long to wait for a pass of the hub thread: the first install gets longer than the later ones.
fn sync_timeout(hooks_installed_before: bool) -> Duration {
    if hooks_installed_before {
        SYNC_TIMEOUT
    } else {
        FIRST_SYNC_TIMEOUT
    }
}

/// Whether the hub thread has to be asked for a pass after a change of the registry: when whether the hooks are
/// wanted flipped, and also when they are wanted and the last pass could not install them (the change is the retry).
fn needs_sync(flipped: bool, wanted: bool, hooks_ok: bool) -> bool {
    flipped || (wanted && !hooks_ok)
}

/// The queue of one subscriber as the hub sees it: the messages posted and not yet taken by the subscriber's thread.
#[derive(Debug)]
pub(super) struct Intake {
    /// Messages of the hub waiting in the thread's queue.
    in_flight: AtomicU32,
    /// Something was lost (an event dropped or a post that failed): a resync is owed.
    overflowed: AtomicBool,
    stats: Arc<EventStats>,
}

impl Intake {
    pub(super) fn new(stats: Arc<EventStats>) -> Self {
        Self {
            in_flight: AtomicU32::new(0),
            overflowed: AtomicBool::new(false),
            stats,
        }
    }

    /// Hub side, before a post: takes a place in the queue. False when the message is not to be posted: a location
    /// event for a queue that holds [`QUEUE_CAP`] already (it is counted, and a resync is owed). Everything else is
    /// posted, whatever the count: a show, hide or destroy that is lost cannot be told from a window that never was.
    fn admit(&self, kind: Option<Kind>) -> bool {
        let waiting = self.in_flight.fetch_add(1, Ordering::AcqRel);
        if waiting >= QUEUE_CAP && kind == Some(Kind::Location) {
            self.in_flight.fetch_sub(1, Ordering::AcqRel);
            self.stats.dropped.fetch_add(1, Ordering::Relaxed);
            self.overflowed.store(true, Ordering::Release);
            return false;
        }
        true
    }

    /// Hub side: the post after `admit` failed (a full queue, or the thread is gone). Counts it and owes a resync.
    fn post_failed(&self) {
        let _ = self
            .in_flight
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                Some(n.saturating_sub(1))
            });
        self.overflowed.store(true, Ordering::Release);
        if self.stats.post_failed() {
            log::warn!("win event hub: a window event could not be posted to a subscriber (queue full or gone)");
        }
    }

    /// Subscriber side: a message of the hub left the queue. Whether a resync is due.
    pub(super) fn received(&self) -> bool {
        let _ = self
            .in_flight
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                Some(n.saturating_sub(1))
            });
        self.resync_due()
    }

    /// Subscriber side: something was lost and the queue has drained: true once, then false until the next loss.
    pub(super) fn resync_due(&self) -> bool {
        self.overflowed.load(Ordering::Acquire)
            && self.in_flight.load(Ordering::Acquire) < RESYNC_BELOW
            && self.overflowed.swap(false, Ordering::AcqRel)
    }
}

/// One subscriber of the registry.
#[derive(Debug)]
struct Sub {
    id: u64,
    /// The thread the events are posted to.
    thread: u32,
    /// Windows of this process are not delivered.
    skip_process: Option<u32>,
    /// Counts for the hooks and is posted to.
    active: bool,
    /// What waits in the thread's queue.
    intake: Arc<Intake>,
}

/// Who listens: the pure state of the hub (no thread, no hook).
#[derive(Debug, Default)]
struct Registry {
    subs: Vec<Sub>,
    next_id: u64,
}

impl Registry {
    /// A new subscriber, active.
    fn add(&mut self, thread: u32, skip_process: Option<u32>, intake: Arc<Intake>) -> u64 {
        self.next_id += 1;
        self.subs.push(Sub {
            id: self.next_id,
            thread,
            skip_process,
            active: true,
            intake,
        });
        self.next_id
    }

    fn remove(&mut self, id: u64) {
        self.subs.retain(|s| s.id != id);
    }

    /// False when the subscriber is gone.
    fn set_active(&mut self, id: u64, on: bool) -> bool {
        match self.subs.iter_mut().find(|s| s.id == id) {
            Some(s) => {
                s.active = on;
                true
            }
            None => false,
        }
    }

    /// The hooks are wanted while any subscriber is active.
    fn hooks_wanted(&self) -> bool {
        self.subs.iter().any(|s| s.active)
    }

    /// Calls `post(subscriber)` for every active subscriber that hears `hwnd`. `process_of` is asked at most once, and
    /// only when a subscriber leaves a process out (0 for a window that is gone, which no process is skipped for).
    fn route(&self, hwnd: isize, process_of: &dyn Fn(isize) -> u32, mut post: impl FnMut(&Sub)) {
        let mut process = None;
        for s in self.subs.iter().filter(|s| s.active) {
            if let Some(skip) = s.skip_process {
                if *process.get_or_insert_with(|| process_of(hwnd)) == skip {
                    continue;
                }
            }
            post(s);
        }
    }
}

/// How far the hub thread has made the hooks match the registry.
#[derive(Debug, Default)]
struct SyncState {
    /// Sync messages asked for.
    requested: u64,
    /// The `requested` the hub thread read before its last pass.
    done: u64,
    /// The last pass left the hooks as the registry wants them.
    hooks_ok: bool,
    /// A pass installed the hooks at least once (the first install may be slow: see [`sync_timeout`]).
    installed_once: bool,
}

/// Puts the hooks in; what the hub thread calls (tests give it another).
type Installer = Box<dyn Fn() -> Vec<HWINEVENTHOOK> + Send + Sync>;

struct Shared {
    registry: Mutex<Registry>,
    sync: Mutex<SyncState>,
    changed: Condvar,
    install: Installer,
    /// The hooks are installed (what the hub thread did last).
    hooks_on: AtomicBool,
    /// Window events posted to subscribers.
    posted: AtomicU64,
}

impl Shared {
    /// Posts the event to every subscriber that hears it. Runs in the hook callback of the hub thread.
    fn fan_out(&self, kind: Kind, hwnd: isize, at: i64) {
        let registry = lock(&self.registry);
        registry.route(hwnd, &window_process, |sub| {
            self.post_to(sub, Some(kind), kind.message(), hwnd as usize, at as isize)
        });
    }

    /// Tells every active subscriber to read the windows again ([`Event::Resync`](super::win_events::Event::Resync)):
    /// the hooks were off a moment ago. A tracker that is paused ignores it.
    fn resync_active(&self) {
        let registry = lock(&self.registry);
        for sub in registry.subs.iter().filter(|s| s.active) {
            self.post_to(sub, None, WM_RESYNC, 0, 0);
        }
    }

    /// One message to a subscriber's thread, counted against its queue. A post that fails owes the subscriber a resync
    /// (it is made when its queue has drained).
    fn post_to(&self, sub: &Sub, kind: Option<Kind>, message: u32, wparam: usize, lparam: isize) {
        if !sub.intake.admit(kind) {
            return;
        }
        // SAFETY: a plain call with values only; it fails when the thread has no queue (any more) or its queue is full.
        let posted =
            unsafe { PostThreadMessageW(sub.thread, message, WPARAM(wparam), LPARAM(lparam)) };
        if posted.is_ok() {
            self.posted.fetch_add(1, Ordering::Relaxed);
        } else {
            sub.intake.post_failed();
        }
    }
}

thread_local! {
    /// The hook callback runs on the hub thread, so what it needs lives here.
    static HUB: RefCell<Option<Arc<Shared>>> = const { RefCell::new(None) };
}

unsafe extern "system" fn on_hub_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    h: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    // The time the callback was entered is what the animations count from.
    let at = qpc_100ns();
    count_callback(event);
    let Some(kind) = classify(event, h, id_object, id_child) else {
        return;
    };
    HUB.with(|hub| {
        if let Ok(hub) = hub.try_borrow() {
            if let Some(shared) = hub.as_ref() {
                shared.fan_out(kind, h.0 as isize, at);
            }
        }
    });
}

/// The hooks of the hub thread, all or none.
fn install_hooks() -> Vec<HWINEVENTHOOK> {
    let hooks: Vec<HWINEVENTHOOK> = ALL_RANGES
        .iter()
        .map(|&(lo, hi)| {
            // SAFETY: `on_hub_event` has the `WINEVENTPROC` signature and only touches this thread's `HUB`;
            // out-of-context hooks run it from this thread's message loop.
            unsafe {
                SetWinEventHook(
                    lo,
                    hi,
                    None,
                    Some(on_hub_event),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            }
        })
        .collect();
    if hooks.iter().any(|h| h.0.is_null()) {
        unhook_all(&hooks);
        return Vec::new();
    }
    hooks
}

/// Makes the hooks match the registry and says so.
fn reconcile(shared: &Shared, hooks: &mut Vec<HWINEVENTHOOK>) {
    let requested = lock(&shared.sync).requested;
    let wanted = lock(&shared.registry).hooks_wanted();
    let mut installed = false;
    if wanted && hooks.is_empty() {
        *hooks = (shared.install)();
        installed = !hooks.is_empty();
        if hooks.is_empty() {
            log::warn!("win event hub: the hooks could not be made; window events are lost");
        }
    } else if !wanted && !hooks.is_empty() {
        unhook_all(hooks);
        hooks.clear();
    }
    shared.hooks_on.store(!hooks.is_empty(), Ordering::SeqCst);
    if installed {
        // Events were lost while the hooks were off, and a subscriber may have listed the windows before they came
        // back (a tracker that resumed, or was made, while this pass removed the hooks): every active subscriber lists
        // them again, now that nothing can be missed.
        shared.resync_active();
    }
    let mut sync = lock(&shared.sync);
    sync.done = requested;
    sync.hooks_ok = !wanted || !hooks.is_empty();
    sync.installed_once |= !hooks.is_empty();
    shared.changed.notify_all();
}

fn hub_thread(shared: Arc<Shared>, ready: mpsc::Sender<u32>) {
    HUB.with(|h| *h.borrow_mut() = Some(shared.clone()));
    // A thread has no message queue until it asks for a message: the first subscriber posts to it.
    let mut msg = MSG::default();
    // SAFETY: `msg` is a live local the call writes into.
    let _ = unsafe { PeekMessageW(&mut msg, None, WM_APP, WM_APP, PM_NOREMOVE) };
    // SAFETY: no preconditions.
    let _ = ready.send(unsafe { GetCurrentThreadId() });
    let mut hooks = Vec::new();
    // `GetMessageW` returns 0 on WM_QUIT and -1 on error: both end the loop.
    // SAFETY: `msg` is a live local the call writes into.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        if msg.hwnd.0.is_null() && msg.message == WM_SYNC {
            reconcile(&shared, &mut hooks);
            continue;
        }
        // SAFETY: `msg` was filled by `GetMessageW`.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    unhook_all(&hooks);
    shared.hooks_on.store(false, Ordering::SeqCst);
    HUB.with(|h| *h.borrow_mut() = None);
}

/// The hook thread and the registry of who listens.
pub struct EventHub {
    shared: Arc<Shared>,
    thread_id: u32,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl EventHub {
    /// Starts the hub thread. It has no hooks until a subscriber is active.
    pub fn start() -> Result<Arc<Self>> {
        Self::start_with(Box::new(install_hooks))
    }

    /// [`EventHub::start`] with the function that makes the hooks.
    fn start_with(install: Installer) -> Result<Arc<Self>> {
        let shared = Arc::new(Shared {
            registry: Mutex::new(Registry::default()),
            sync: Mutex::new(SyncState::default()),
            changed: Condvar::new(),
            install,
            hooks_on: AtomicBool::new(false),
            posted: AtomicU64::new(0),
        });
        let (ready_tx, ready_rx) = mpsc::channel();
        let thread_shared = shared.clone();
        let thread = thread::Builder::new()
            .name("win-event-hub".into())
            .spawn(move || hub_thread(thread_shared, ready_tx))
            .map_err(BackdropError::Thread)?;
        let thread_id = ready_rx
            .recv()
            .map_err(|_| BackdropError::Missing("the hub thread ended early"))?;
        Ok(Arc::new(Self {
            shared,
            thread_id,
            thread: Mutex::new(Some(thread)),
        }))
    }

    /// The hub thread's id (what a measurement reads the cycles of).
    #[cfg(test)]
    pub(super) fn thread_id(&self) -> u32 {
        self.thread_id
    }

    /// Whether the hooks are installed.
    #[cfg(test)]
    fn hooks_on(&self) -> bool {
        self.shared.hooks_on.load(Ordering::SeqCst)
    }

    /// Asks the hub thread to make the hooks match the registry; the number to wait for.
    fn request_sync(&self) -> u64 {
        let epoch = {
            let mut sync = lock(&self.shared.sync);
            sync.requested += 1;
            sync.requested
        };
        // SAFETY: a plain call with values only; it fails when the thread is gone.
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_SYNC, WPARAM(0), LPARAM(0)) };
        epoch
    }

    /// Waits until the hub thread made a pass for `epoch`; whether the hooks were as wanted after it.
    fn wait_sync(&self, epoch: u64) -> bool {
        let sync = lock(&self.shared.sync);
        let timeout = sync_timeout(sync.installed_once);
        let (sync, _) = self
            .shared
            .changed
            .wait_timeout_while(sync, timeout, |s| s.done < epoch)
            .unwrap_or_else(|p| p.into_inner());
        sync.done >= epoch && sync.hooks_ok
    }

    /// Changes the registry and tells the hub thread (without waiting) when that changes whether the hooks are wanted,
    /// or when they are wanted and the last pass could not make them (this change is the retry).
    fn change<R>(&self, f: impl FnOnce(&mut Registry) -> R) -> R {
        let (result, flipped, wanted) = {
            let mut registry = lock(&self.shared.registry);
            let before = registry.hooks_wanted();
            let result = f(&mut registry);
            let wanted = registry.hooks_wanted();
            (result, before != wanted, wanted)
        };
        // Not under the registry lock: the hub thread takes `sync` and `registry` one after the other too.
        let hooks_ok = lock(&self.shared.sync).hooks_ok;
        if needs_sync(flipped, wanted, hooks_ok) {
            self.request_sync();
        }
        result
    }

    /// Puts the thread `thread` in the hub's hearing (active) and waits until the hooks are in. Call it on that
    /// thread, once its message queue exists. `Err` when the hooks cannot be made (nothing stays subscribed).
    ///
    /// It always waits for a pass of the hub thread, also when the hooks look installed: a pass that removes them may be
    /// running (the last subscriber suspended a moment ago), and a list of the windows made before the hooks are back
    /// would miss events. The pass that installs them posts a resync to this subscriber too.
    pub(super) fn subscribe(
        self: &Arc<Self>,
        thread: u32,
        skip_process: Option<u32>,
        stats: Arc<EventStats>,
    ) -> Result<Subscription> {
        let intake = Arc::new(Intake::new(stats));
        let id = self.change(|r| r.add(thread, skip_process, intake.clone()));
        let subscription = Subscription {
            control: Control {
                hub: self.clone(),
                id,
            },
            intake,
        };
        let epoch = self.request_sync();
        if !self.wait_sync(epoch) {
            // Dropping the subscription takes the thread out again.
            return Err(BackdropError::Unsupported("SetWinEventHook failed"));
        }
        Ok(subscription)
    }

    /// Makes the hooks match the registry and waits for it (a test's way to see the result of `set_active`).
    #[cfg(test)]
    fn settle(&self) {
        let epoch = self.request_sync();
        self.wait_sync(epoch);
    }
}

impl Drop for EventHub {
    fn drop(&mut self) {
        if let Some(t) = lock(&self.thread).take() {
            // SAFETY: a plain call with values only.
            let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
            let _ = t.join();
        }
    }
}

/// Puts a subscriber in or out of the hub's hearing; does not end the subscription.
#[derive(Clone)]
pub(super) struct Control {
    hub: Arc<EventHub>,
    id: u64,
}

impl Control {
    /// `on`: the subscriber is posted to and counts for the hooks. Nothing waits; nothing happens for a subscriber that
    /// ended.
    pub(super) fn set_active(&self, on: bool) {
        self.hub.change(|r| r.set_active(self.id, on));
    }
}

/// A thread in the hub's hearing; dropping it takes the thread out (and the hooks off when it was the last active one).
pub(super) struct Subscription {
    control: Control,
    intake: Arc<Intake>,
}

impl Subscription {
    pub(super) fn control(&self) -> Control {
        self.control.clone()
    }

    /// The count of what waits in the thread's queue (the subscriber's side of it).
    pub(super) fn intake(&self) -> Arc<Intake> {
        self.intake.clone()
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let c = &self.control;
        c.hub.change(|r| r.remove(c.id));
    }
}

/// The hub of the process, made at the first subscription.
static SHARED: Mutex<Option<Arc<EventHub>>> = Mutex::new(None);

/// The hub every tracker of the process listens to.
pub(super) fn shared() -> Result<Arc<EventHub>> {
    let mut slot = lock(&SHARED);
    if let Some(hub) = slot.as_ref() {
        return Ok(hub.clone());
    }
    let hub = EventHub::start()?;
    *slot = Some(hub.clone());
    Ok(hub)
}

#[cfg(test)]
mod tests;
