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
//! * **The first subscriber waits** until the hooks are in (the tracker is made on a worker, not the UI thread) and
//!   gets the error when they cannot be made; a later change of activity never waits.
//! * **Own process.** A subscriber that leaves the windows of a process out is not woken for them; the process of a
//!   window is asked once per event.
//! * **Order and loss.** A subscriber is in the hearing before its first window list is made, so an event after the
//!   list is queued on its thread. The registry lock is held while the hub posts, so a subscriber that leaves is not
//!   posted to afterwards (a thread id may be reused once its thread is gone); an event already in a queue is dropped
//!   with the thread, or by the handler's pause.
//!
//! The hub thread lives from the first subscription to the end of the process (asleep, it costs a stack that is
//! reserved and not committed); [`EventHub::start`] makes private hubs, which end when dropped, for tests.

use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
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
            DispatchMessageW, GetMessageW, PeekMessageW, PostThreadMessageW, TranslateMessage, MSG, PM_NOREMOVE,
            WM_APP, WM_QUIT,
        },
    },
};

use super::{
    error::{BackdropError, Result},
    win_events::{classify, count_callback, unhook_all, Kind, ALL_RANGES, WINEVENT_OUTOFCONTEXT},
    windows_set::window_process,
};
use crate::clock::qpc_100ns;

/// Message that tells the hub thread to make the hooks match the registry.
const WM_SYNC: u32 = WM_APP + 9;
/// How long the first subscriber waits for the hooks.
const SYNC_TIMEOUT: Duration = Duration::from_secs(5);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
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
}

/// Who listens: the pure state of the hub (no thread, no hook).
#[derive(Debug, Default)]
struct Registry {
    subs: Vec<Sub>,
    next_id: u64,
}

impl Registry {
    /// A new subscriber, active.
    fn add(&mut self, thread: u32, skip_process: Option<u32>) -> u64 {
        self.next_id += 1;
        self.subs.push(Sub { id: self.next_id, thread, skip_process, active: true });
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

    /// Calls `post(thread)` for every active subscriber that hears `hwnd`. `process_of` is asked at most once, and only
    /// when a subscriber leaves a process out (0 for a window that is gone, which no process is skipped for).
    fn route(&self, hwnd: isize, process_of: &dyn Fn(isize) -> u32, mut post: impl FnMut(u32)) {
        let mut process = None;
        for s in self.subs.iter().filter(|s| s.active) {
            if let Some(skip) = s.skip_process {
                if *process.get_or_insert_with(|| process_of(hwnd)) == skip {
                    continue;
                }
            }
            post(s.thread);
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
}

struct Shared {
    registry: Mutex<Registry>,
    sync: Mutex<SyncState>,
    changed: Condvar,
    /// The hooks are installed (what the hub thread did last).
    hooks_on: AtomicBool,
    /// Window events posted to subscribers.
    posted: AtomicU64,
}

impl Shared {
    /// Posts the event to every subscriber that hears it. Runs in the hook callback of the hub thread.
    fn fan_out(&self, kind: Kind, hwnd: isize, at: i64) {
        let registry = lock(&self.registry);
        registry.route(hwnd, &window_process, |thread| {
            // SAFETY: a plain call with values only; it fails when the thread has no queue (any more).
            let posted = unsafe { PostThreadMessageW(thread, kind.message(), WPARAM(hwnd as usize), LPARAM(at as isize)) };
            if posted.is_ok() {
                self.posted.fetch_add(1, Ordering::Relaxed);
            }
        });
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
            unsafe { SetWinEventHook(lo, hi, None, Some(on_hub_event), 0, 0, WINEVENT_OUTOFCONTEXT) }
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
    if wanted && hooks.is_empty() {
        *hooks = install_hooks();
        if hooks.is_empty() {
            log::warn!("win event hub: the hooks could not be made; window events are lost");
        }
    } else if !wanted && !hooks.is_empty() {
        unhook_all(hooks);
        hooks.clear();
    }
    shared.hooks_on.store(!hooks.is_empty(), Ordering::SeqCst);
    let mut sync = lock(&shared.sync);
    sync.done = requested;
    sync.hooks_ok = !wanted || !hooks.is_empty();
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
        let shared = Arc::new(Shared {
            registry: Mutex::new(Registry::default()),
            sync: Mutex::new(SyncState::default()),
            changed: Condvar::new(),
            hooks_on: AtomicBool::new(false),
            posted: AtomicU64::new(0),
        });
        let (ready_tx, ready_rx) = mpsc::channel();
        let thread_shared = shared.clone();
        let thread = thread::Builder::new()
            .name("win-event-hub".into())
            .spawn(move || hub_thread(thread_shared, ready_tx))
            .map_err(BackdropError::Thread)?;
        let thread_id = ready_rx.recv().map_err(|_| BackdropError::Missing("the hub thread ended early"))?;
        Ok(Arc::new(Self { shared, thread_id, thread: Mutex::new(Some(thread)) }))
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
        let (sync, _) = self
            .shared
            .changed
            .wait_timeout_while(sync, SYNC_TIMEOUT, |s| s.done < epoch)
            .unwrap_or_else(|p| p.into_inner());
        sync.done >= epoch && sync.hooks_ok
    }

    /// Changes the registry and, when that changes whether the hooks are wanted, tells the hub thread (without waiting).
    fn change<R>(&self, f: impl FnOnce(&mut Registry) -> R) -> R {
        let (result, flipped) = {
            let mut registry = lock(&self.shared.registry);
            let before = registry.hooks_wanted();
            let result = f(&mut registry);
            (result, before != registry.hooks_wanted())
        };
        if flipped {
            self.request_sync();
        }
        result
    }

    /// Puts the thread `thread` in the hub's hearing (active) and waits until the hooks are in. Call it on that
    /// thread, once its message queue exists. `Err` when the hooks cannot be made (nothing stays subscribed).
    pub(super) fn subscribe(self: &Arc<Self>, thread: u32, skip_process: Option<u32>) -> Result<Subscription> {
        let id = self.change(|r| r.add(thread, skip_process));
        let subscription = Subscription { control: Control { hub: self.clone(), id } };
        // The hooks may be in already (another subscriber) and need no wait; they may also have failed for a former one.
        if !self.shared.hooks_on.load(Ordering::SeqCst) || !lock(&self.shared.sync).hooks_ok {
            let epoch = self.request_sync();
            if !self.wait_sync(epoch) {
                // Dropping the subscription takes the thread out again.
                return Err(BackdropError::Unsupported("SetWinEventHook failed"));
            }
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
}

impl Subscription {
    pub(super) fn control(&self) -> Control {
        self.control.clone()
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
mod tests {
    use super::*;
    use crate::backdrop::{
        geometry::Region,
        mirror_window::create_hidden_window,
        win_events::{Event, Scope, WinEventWatcher},
    };
    use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;

    fn routed(registry: &Registry, hwnd: isize, process_of: &dyn Fn(isize) -> u32) -> Vec<u32> {
        let mut threads = Vec::new();
        registry.route(hwnd, process_of, |t| threads.push(t));
        threads
    }

    #[test]
    fn the_hooks_are_wanted_while_any_subscriber_is_active() {
        let mut r = Registry::default();
        assert!(!r.hooks_wanted());
        let a = r.add(10, None);
        assert!(r.hooks_wanted());
        let b = r.add(11, None);
        assert!(r.set_active(a, false));
        assert!(r.hooks_wanted(), "b is still active");
        assert!(r.set_active(b, false));
        assert!(!r.hooks_wanted(), "all suspended");
        assert!(r.set_active(a, true));
        assert!(r.hooks_wanted());
        r.remove(a);
        assert!(!r.hooks_wanted(), "only a suspended one is left");
        r.remove(b);
        assert!(!r.set_active(b, true), "a subscriber that left cannot come back");
        assert!(!r.hooks_wanted());
    }

    #[test]
    fn an_event_goes_to_the_active_subscribers_that_hear_the_window() {
        let mut r = Registry::default();
        let a = r.add(10, None);
        let b = r.add(11, Some(7));
        let _c = r.add(12, Some(8));
        let process_of = |h: isize| if h == 100 { 7 } else { 9 };
        // Window 100 is of process 7: b leaves it out; c skips process 8 only.
        assert_eq!(routed(&r, 100, &process_of), vec![10, 12]);
        assert_eq!(routed(&r, 200, &process_of), vec![10, 11, 12]);
        r.set_active(a, false);
        assert_eq!(routed(&r, 200, &process_of), vec![11, 12], "a suspended subscriber hears nothing");
        r.remove(b);
        assert_eq!(routed(&r, 200, &process_of), vec![12]);
    }

    #[test]
    fn the_process_of_a_window_is_asked_once_and_only_when_a_subscriber_skips_one() {
        let asked = std::cell::Cell::new(0);
        let process_of = |_: isize| {
            asked.set(asked.get() + 1);
            1
        };
        let mut r = Registry::default();
        r.add(10, None);
        routed(&r, 5, &process_of);
        assert_eq!(asked.get(), 0, "nobody skips a process");
        r.add(11, Some(2));
        r.add(12, Some(3));
        assert_eq!(routed(&r, 5, &process_of), vec![10, 11, 12]);
        assert_eq!(asked.get(), 1, "once for both");
    }

    #[test]
    fn a_window_that_is_gone_is_not_of_a_skipped_process() {
        let mut r = Registry::default();
        r.add(10, Some(7));
        assert_eq!(routed(&r, 5, &|_| 0), vec![10]);
    }

    #[test]
    fn a_kind_is_carried_by_its_message_and_back() {
        for kind in Kind::ALL {
            assert_eq!(Kind::from_message(kind.message()), Some(kind));
        }
        assert_eq!(Kind::from_message(Kind::ALL[0].message() - 1), None);
        assert_eq!(Kind::from_message(Kind::Uncloaked.message() + 1), None);
        assert_eq!(Kind::from_message(0), None);
    }

    /// A watcher in the shared hearing of `hub` that sends the hwnd of every window event to the channel.
    fn listener(hub: &Arc<EventHub>, skip_process: Option<u32>) -> (WinEventWatcher, mpsc::Receiver<(Kind, isize)>) {
        let (tx, rx) = mpsc::channel();
        let watcher = WinEventWatcher::start_in(Scope::Shared { skip_process }, Some(hub.clone()), move || {
            Ok(move |event: Event| {
                if let Event::Window { kind, hwnd, .. } = event {
                    let _ = tx.send((kind, hwnd));
                }
            })
        })
        .expect("shared watcher");
        (watcher, rx)
    }

    /// Makes a window (shown: a `Show` event) and returns it; the caller destroys it.
    fn make_window() -> isize {
        create_hidden_window(Region { x: 0, y: 0, w: 32, h: 32 }).expect("a window").0 as isize
    }

    fn destroy(h: isize) {
        // SAFETY: the window was made by the test, on this thread.
        let _ = unsafe { DestroyWindow(crate::backdrop::fidelity::hwnd(h)) };
    }

    /// Waits for an event of `kind` for window `h`; false after the time.
    fn hears(rx: &mpsc::Receiver<(Kind, isize)>, kind: Kind, h: isize, wait: Duration) -> bool {
        let until = std::time::Instant::now() + wait;
        while let Some(left) = until.checked_duration_since(std::time::Instant::now()) {
            match rx.recv_timeout(left) {
                Ok((k, w)) if k == kind && w == h => return true,
                Ok(_) => {}
                Err(_) => return false,
            }
        }
        false
    }

    const WAIT: Duration = Duration::from_secs(5);

    #[test]
    fn the_hooks_are_on_with_the_first_active_subscriber_and_off_with_the_last() {
        let hub = EventHub::start().expect("hub");
        assert!(!hub.hooks_on(), "nobody listens yet");
        let (mut a, _ra) = listener(&hub, None);
        assert!(hub.hooks_on(), "the first subscriber waited for the hooks");
        let (mut b, _rb) = listener(&hub, None);
        assert!(hub.hooks_on());
        a.set_hooks(false);
        hub.settle();
        assert!(hub.hooks_on(), "b still listens");
        b.set_hooks(false);
        hub.settle();
        assert!(!hub.hooks_on(), "both suspended");
        a.set_hooks(true);
        hub.settle();
        assert!(hub.hooks_on(), "a resumed");
        a.stop();
        hub.settle();
        assert!(!hub.hooks_on(), "the last active one ended; b is only suspended");
        b.stop();
    }

    #[test]
    fn every_active_subscriber_hears_a_window_event_and_a_suspended_one_does_not() {
        let hub = EventHub::start().expect("hub");
        let (mut a, ra) = listener(&hub, None);
        let (mut b, rb) = listener(&hub, None);
        let (mut c, rc) = listener(&hub, None);
        c.set_hooks(false);
        let h = make_window();
        assert!(hears(&ra, Kind::Show, h, WAIT), "a hears the show");
        assert!(hears(&rb, Kind::Show, h, WAIT), "b hears the show");
        // The same event reached both: wait for the window to go as well.
        destroy(h);
        assert!(hears(&ra, Kind::Destroy, h, WAIT));
        assert!(hears(&rb, Kind::Destroy, h, WAIT));
        assert!(!hears(&rc, Kind::Show, h, Duration::from_millis(200)), "c is suspended");
        // A resumed subscriber hears again.
        c.set_hooks(true);
        let h2 = make_window();
        assert!(hears(&rc, Kind::Show, h2, WAIT), "c resumed");
        destroy(h2);
        a.stop();
        b.stop();
        c.stop();
    }

    #[test]
    fn a_subscriber_that_leaves_our_process_out_does_not_hear_our_windows() {
        let hub = EventHub::start().expect("hub");
        let (mut skipping, rs) = listener(&hub, Some(std::process::id()));
        let (mut plain, rp) = listener(&hub, None);
        let h = make_window();
        assert!(hears(&rp, Kind::Show, h, WAIT));
        destroy(h);
        assert!(hears(&rp, Kind::Destroy, h, WAIT));
        // Everything the skipping one heard was posted before what `plain` heard last; nothing of the window came.
        let mut ours = false;
        while let Ok((_, w)) = rs.try_recv() {
            ours |= w == h;
        }
        assert!(!ours, "a window of our process reached a subscriber that skips it");
        skipping.stop();
        plain.stop();
    }

    #[test]
    fn a_subscriber_that_ends_during_delivery_costs_the_others_nothing() {
        let hub = EventHub::start().expect("hub");
        let (mut keep, rk) = listener(&hub, None);
        let leavers: Vec<_> = (0..4).map(|_| listener(&hub, None)).collect();
        let stopper = thread::spawn(move || {
            for (mut w, _rx) in leavers {
                w.stop();
            }
        });
        // Windows come and go while the subscribers leave.
        let mut windows = Vec::new();
        for _ in 0..6 {
            windows.push(make_window());
        }
        for h in &windows {
            destroy(*h);
        }
        stopper.join().expect("the leavers ended");
        let last = make_window();
        assert!(hears(&rk, Kind::Show, last, WAIT), "the one that stayed hears on");
        destroy(last);
        keep.stop();
        hub.settle();
        assert!(!hub.hooks_on());
    }

    #[test]
    fn a_handler_that_fails_to_build_leaves_no_subscriber_and_no_hooks() {
        let hub = EventHub::start().expect("hub");
        let failed = WinEventWatcher::start_in(Scope::Shared { skip_process: None }, Some(hub.clone()), || -> Result<fn(Event)> {
            Err(BackdropError::Unsupported("test"))
        });
        assert!(matches!(failed, Err(BackdropError::Unsupported("test"))));
        hub.settle();
        assert!(!hub.hooks_on());
        assert!(!lock(&hub.shared.registry).hooks_wanted());
    }

    #[test]
    fn commands_reach_a_shared_watcher_and_it_stops() {
        let hub = EventHub::start().expect("hub");
        let (tx, rx) = mpsc::channel();
        let mut watcher = WinEventWatcher::start_in(Scope::Shared { skip_process: None }, Some(hub.clone()), move || {
            Ok(move |event: Event| {
                if let Event::Command(c) = event {
                    let _ = tx.send(c);
                }
            })
        })
        .expect("shared watcher");
        watcher.post(7);
        assert_eq!(rx.recv_timeout(WAIT), Ok(7));
        watcher.stop();
        watcher.stop();
    }

    #[test]
    fn a_hub_shuts_down_with_subscribers_gone_and_its_hooks_off() {
        let hub = EventHub::start().expect("hub");
        let (mut a, _ra) = listener(&hub, None);
        a.stop();
        // The watcher holds the hub too (its control).
        drop(a);
        let shared = hub.shared.clone();
        drop(hub);
        assert!(!shared.hooks_on.load(Ordering::SeqCst));
        assert_eq!(Arc::strong_count(&shared), 1, "the hub thread let go of the state");
    }
}
