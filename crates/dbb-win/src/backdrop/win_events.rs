//! `SetWinEventHook`, out of context, on a thread of its own: window events as messages to a
//! thread that sleeps in `GetMessageW`. No timer, no polling.
//!
//! The events are the ones that can change which windows are behind a region or in front of a
//! monitor: show, hide, reorder, destroy, cloak, uncloak, minimise, foreground, move/size
//! start and end, and location change. A change of the z-order of top-level windows is
//! announced as `EVENT_OBJECT_REORDER` of the *desktop window's* client object, not as an event
//! of the window that moved (LB2 measured it), so that one is delivered with the desktop window as
//! its `hwnd`.
//!
//! A hook callback has no user-data pointer, so the handler lives in a `thread_local` of the hook
//! thread: one [`WinEventWatcher`] is one thread and owns its handler; there is no state shared
//! between watchers of [`Scope::All`] and [`Scope::Foreground`].
//!
//! A watcher of [`Scope::Shared`] has no hooks of its own: it is a thread that sleeps in `GetMessageW` and hears the
//! window events that the process-wide hook thread of [`win_event_hub`](super::win_event_hub) posts to it. The system
//! calls one hook thread for every window event, whoever listens, so the cost of listening is paid once.

use std::{
    cell::{Cell, RefCell},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    System::Threading::GetCurrentThreadId,
    UI::{
        Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
        WindowsAndMessaging::{
            DispatchMessageW, GetAncestor, GetDesktopWindow, GetForegroundWindow, GetMessageW,
            GetWindowThreadProcessId, PeekMessageW, PostThreadMessageW, TranslateMessage,
            GA_PARENT, MSG, PM_NOREMOVE, WM_APP, WM_QUIT,
        },
    },
};

use super::{
    error::{BackdropError, Result},
    win_event_hub::{Control, EventHub},
};
use crate::clock::qpc_100ns;

/// What happened to a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The foreground window changed.
    Foreground,
    /// The user started moving or resizing a window.
    MoveSizeStart,
    /// The user stopped moving or resizing a window.
    MoveSizeEnd,
    /// A window is being minimised.
    MinimizeStart,
    /// A window was restored from minimised.
    MinimizeEnd,
    /// A window was destroyed.
    Destroy,
    /// A window was shown.
    Show,
    /// A window was hidden.
    Hide,
    /// The z-order changed (`hwnd` is the desktop window).
    Reorder,
    /// A window moved or resized.
    Location,
    /// A window was cloaked.
    Cloaked,
    /// A window was uncloaked.
    Uncloaked,
}

const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const EVENT_SYSTEM_MOVESIZESTART: u32 = 0x000A;
const EVENT_SYSTEM_MOVESIZEEND: u32 = 0x000B;
const EVENT_SYSTEM_MINIMIZESTART: u32 = 0x0016;
const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x0017;
const EVENT_OBJECT_DESTROY: u32 = 0x8001;
const EVENT_OBJECT_SHOW: u32 = 0x8002;
const EVENT_OBJECT_HIDE: u32 = 0x8003;
const EVENT_OBJECT_REORDER: u32 = 0x8004;
const EVENT_OBJECT_LOCATIONCHANGE: u32 = 0x800B;
const EVENT_OBJECT_CLOAKED: u32 = 0x8017;
const EVENT_OBJECT_UNCLOAKED: u32 = 0x8018;
const OBJID_WINDOW: i32 = 0;
pub(super) const WINEVENT_OUTOFCONTEXT: u32 = 0;

/// The event ranges of a [`Scope::All`] hook set (and of the shared hook thread).
pub(super) const ALL_RANGES: [(u32, u32); 6] = [
    (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
    (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
    (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
    (EVENT_OBJECT_DESTROY, EVENT_OBJECT_REORDER),
    (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
    (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
];

/// First message of the window events the shared hook thread posts to a [`Scope::Shared`] watcher: `WM_EVENT_BASE`
/// plus the [`Kind`] as a number, `wParam` the window, `lParam` the time of the hook callback.
pub(super) const WM_EVENT_BASE: u32 = WM_APP + 16;

impl Kind {
    /// Every kind, in the order of its number.
    pub(super) const ALL: [Kind; 12] = [
        Kind::Foreground,
        Kind::MoveSizeStart,
        Kind::MoveSizeEnd,
        Kind::MinimizeStart,
        Kind::MinimizeEnd,
        Kind::Destroy,
        Kind::Show,
        Kind::Hide,
        Kind::Reorder,
        Kind::Location,
        Kind::Cloaked,
        Kind::Uncloaked,
    ];

    /// The thread message that carries this kind to a shared watcher.
    pub(super) fn message(self) -> u32 {
        WM_EVENT_BASE + self as u32
    }

    /// The kind a thread message of a shared watcher carries.
    pub(super) fn from_message(message: u32) -> Option<Self> {
        Self::ALL
            .get(message.checked_sub(WM_EVENT_BASE)? as usize)
            .copied()
    }

    fn from_event(event: u32) -> Option<Self> {
        Some(match event {
            EVENT_SYSTEM_FOREGROUND => Kind::Foreground,
            EVENT_SYSTEM_MOVESIZESTART => Kind::MoveSizeStart,
            EVENT_SYSTEM_MOVESIZEEND => Kind::MoveSizeEnd,
            EVENT_SYSTEM_MINIMIZESTART => Kind::MinimizeStart,
            EVENT_SYSTEM_MINIMIZEEND => Kind::MinimizeEnd,
            EVENT_OBJECT_DESTROY => Kind::Destroy,
            EVENT_OBJECT_SHOW => Kind::Show,
            EVENT_OBJECT_HIDE => Kind::Hide,
            EVENT_OBJECT_REORDER => Kind::Reorder,
            EVENT_OBJECT_LOCATIONCHANGE => Kind::Location,
            EVENT_OBJECT_CLOAKED => Kind::Cloaked,
            EVENT_OBJECT_UNCLOAKED => Kind::Uncloaked,
            _ => return None,
        })
    }

    /// True for events that can change which windows are behind a region, or their order.
    pub fn is_structural(self) -> bool {
        !matches!(
            self,
            Kind::Location | Kind::MoveSizeStart | Kind::MoveSizeEnd
        )
    }
}

/// What the hook thread hands to the handler.
#[derive(Clone, Copy, Debug)]
pub enum Event {
    /// A window event (already filtered to top-level windows).
    Window {
        /// What happened.
        kind: Kind,
        /// The window (`HWND` as an integer).
        hwnd: isize,
        /// When the hook callback was entered ([`qpc_100ns`] units), before the handler's own work:
        /// the time an animation counts from.
        at: i64,
    },
    /// A command posted with [`WinEventWatcher::post`].
    Command(usize),
    /// Window events may have been lost (a [`Scope::Shared`] watcher only): the hub put its hooks in again after they
    /// were off, or this watcher's queue overflowed and dropped location events. The handler should read the windows
    /// as they are now instead of trusting what it kept.
    Resync,
}

/// How many callbacks the system made and how many reached the handler.
///
/// For a [`Scope::All`] or [`Scope::Foreground`] watcher these are the callbacks of its own hooks. For a
/// [`Scope::Shared`] watcher there are no callbacks of its own: the hub thread takes them once for the whole process
/// (see [`callback_counts`], which therefore no longer grows with the number of watchers), and `callbacks` and
/// `delivered` both count the window events that reached this watcher's thread (the top-level window events that
/// passed the hub's filter, minus the ones it dropped).
#[derive(Debug, Default)]
pub struct EventStats {
    /// Every callback (any object: caret, cursor, child windows); shared watcher: the window events that reached it.
    pub callbacks: AtomicU64,
    /// Callbacks for a top-level window that the handler saw; shared watcher: as `callbacks`.
    pub delivered: AtomicU64,
    /// Location events the hub did not post because this watcher's queue was full (shared watcher).
    pub dropped: AtomicU64,
    /// Thread messages that could not be posted to the watcher's thread: the queue was full or the thread is gone
    /// (commands, hook switches, events of the hub).
    pub failed_posts: AtomicU64,
}

impl EventStats {
    /// Counts a failed post. True for the failures that are worth a log line (the first, then every power of two).
    pub(super) fn post_failed(&self) -> bool {
        (self.failed_posts.fetch_add(1, Ordering::Relaxed) + 1).is_power_of_two()
    }
}

type Handler = Box<dyn FnMut(Event)>;

/// Which windows the watcher hears.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Every window of the system (`EVENT_OBJECT_LOCATIONCHANGE` alone is hundreds of callbacks a second).
    All,
    /// The foreground change from everywhere; everything else (show, hide, destroy, cloak, minimise, move/size end) only
    /// from the thread of the foreground window. The hooks for that thread are made again at every foreground
    /// change. For a watcher that cares about the foreground window alone (fullscreen detection).
    Foreground,
    /// The events of [`Scope::All`], from the one hook thread of the process
    /// ([`win_event_hub`](super::win_event_hub)) instead of hooks of its own: the thread only wakes for the top-level
    /// window events that reach it. `skip_process`: the windows of that process are never delivered (a tracker that
    /// leaves them out would drop them anyway). [`WinEventWatcher::set_hooks`] puts the watcher in or out of the
    /// hub's hearing; the hooks of the process are on while any watcher is in.
    Shared {
        /// Windows of this process id are not delivered.
        skip_process: Option<u32>,
    },
}

thread_local! {
    /// The hook callback runs on the hook thread, so its state lives here.
    static STATE: RefCell<Option<(Handler, Arc<EventStats>)>> = const { RefCell::new(None) };
    /// [`Scope::Foreground`]: the thread the scoped hooks listen to and the hooks.
    static FOLLOW: RefCell<Option<Follow>> = const { RefCell::new(None) };
    /// The watcher of this thread is a [`Scope::Foreground`] one.
    static FOLLOW_MODE: Cell<bool> = const { Cell::new(false) };
}

/// The scoped hooks of a [`Scope::Foreground`] watcher.
struct Follow {
    scope: (u32, u32),
    hooks: Vec<HWINEVENTHOOK>,
}

/// Event ranges that only the foreground thread's windows report to a [`Scope::Foreground`] watcher.
///
/// No `EVENT_OBJECT_LOCATIONCHANGE` (owner decision 2026-12-05): a busy foreground window (a Chromium app) sends
/// hundreds a second. Fullscreen changes come from `ABN_FULLSCREENAPP`, the foreground change, show/hide and the end
/// of a move or resize instead.
const FOREGROUND_RANGES: [(u32, u32); 4] = [
    (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
    (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
    (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
    (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
];

/// (process id, thread id) of the thread that owns `h`.
fn thread_scope(h: HWND) -> Option<(u32, u32)> {
    let mut pid = 0u32;
    // SAFETY: `pid` is a live local the call writes through.
    let tid = unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    (tid != 0 && pid != 0).then_some((pid, tid))
}

/// Hooks [`FOREGROUND_RANGES`] for the thread of `h` instead of the one heard so far (hook thread only). Does
/// nothing when it is the same thread.
fn follow_window(h: HWND) {
    let Some(scope) = thread_scope(h) else { return };
    FOLLOW.with(|f| {
        let Ok(mut f) = f.try_borrow_mut() else {
            return;
        };
        if f.as_ref().is_some_and(|c| c.scope == scope) {
            return;
        }
        if let Some(old) = f.take() {
            unhook_all(&old.hooks);
        }
        let hooks: Vec<HWINEVENTHOOK> = FOREGROUND_RANGES
            .iter()
            .map(|&(lo, hi)| {
                // SAFETY: as the hooks of `hook_thread`; the ids scope the hook to one thread.
                unsafe {
                    SetWinEventHook(
                        lo,
                        hi,
                        None,
                        Some(on_win_event),
                        scope.0,
                        scope.1,
                        WINEVENT_OUTOFCONTEXT,
                    )
                }
            })
            .collect();
        *f = Some(Follow { scope, hooks });
    });
}

pub(super) fn unhook_all(hooks: &[HWINEVENTHOOK]) {
    for hook in hooks.iter().filter(|h| !h.0.is_null()) {
        // SAFETY: the handle came from `SetWinEventHook` on this thread.
        let _ = unsafe { UnhookWinEvent(*hook) };
    }
}

/// Callbacks of all hook threads of the process by event (system events `0x0000..0x0020`, object events
/// `0x8000..0x8020`), for the shell's `DBB_TRACE` wake-up counts. Read with [`callback_counts`]. The shared hub thread
/// ([`Scope::Shared`]) counts each callback once, however many watchers listen to it: the totals do not grow with the
/// number of sources (unlike the sum of the [`EventStats`] of own-hook watchers).
static CALLBACKS: [AtomicU64; 64] = [const { AtomicU64::new(0) }; 64];

fn callback_slot(event: u32) -> usize {
    (event & 0x1F) as usize + if event >= 0x8000 { 32 } else { 0 }
}

/// Counts a callback of the process in [`callback_counts`].
pub(super) fn count_callback(event: u32) {
    CALLBACKS[callback_slot(event)].fetch_add(1, Ordering::Relaxed);
}

/// How many callbacks each event had so far: `(event, count)` for the events that had any.
pub fn callback_counts() -> Vec<(u32, u64)> {
    CALLBACKS
        .iter()
        .enumerate()
        .filter_map(|(i, n)| {
            let n = n.load(Ordering::Relaxed);
            (n != 0).then_some(((if i >= 32 { 0x8000 } else { 0 }) | (i as u32 & 0x1F), n))
        })
        .collect()
}

/// True when `h` is a top-level window (its parent is the desktop).
fn is_top_level(h: HWND) -> bool {
    // SAFETY: plain calls with a handle by value; `GetAncestor` returns the desktop for a
    // top-level window (and for the desktop itself), a program's window for a child.
    unsafe { GetAncestor(h, GA_PARENT) == GetDesktopWindow() }
}

/// The kind of a hook callback that a handler cares about: an event of a window object (or the desktop's reorder),
/// of a known kind, for a top-level window. `GetAncestor` fails for a window that is gone, and an out-of-context
/// callback runs after the window was destroyed: the `Destroy` of a top-level window would never get through the
/// test, so it is delivered without it (a child window's `Destroy` comes too, so the handler ignores windows it does
/// not know).
pub(super) fn classify(event: u32, h: HWND, id_object: i32, id_child: i32) -> Option<Kind> {
    // SAFETY: no preconditions.
    let desktop_reorder = event == EVENT_OBJECT_REORDER && h == unsafe { GetDesktopWindow() };
    if !desktop_reorder && (id_object != OBJID_WINDOW || id_child != 0 || h.0.is_null()) {
        return None;
    }
    let kind = Kind::from_event(event)?;
    if !desktop_reorder && kind != Kind::Destroy && !is_top_level(h) {
        return None;
    }
    Some(kind)
}

unsafe extern "system" fn on_win_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    h: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    // Before anything else (`EnumWindows`, `GetAncestor` and the handler come later): the time the
    // callback was entered is what the animations count from.
    let at = qpc_100ns();
    count_callback(event);
    if event == EVENT_SYSTEM_FOREGROUND && FOLLOW_MODE.with(Cell::get) {
        follow_window(h);
    }
    STATE.with(|s| {
        // The handler is already running (it pumped messages): drop the event.
        let Ok(mut s) = s.try_borrow_mut() else {
            return;
        };
        let Some((handler, stats)) = s.as_mut() else {
            return;
        };
        stats.callbacks.fetch_add(1, Ordering::Relaxed);
        let Some(kind) = classify(event, h, id_object, id_child) else {
            return;
        };
        stats.delivered.fetch_add(1, Ordering::Relaxed);
        handler(Event::Window {
            kind,
            hwnd: h.0 as isize,
            at,
        });
    });
}

/// Message that carries a command to the hook thread (`wparam` is the command).
const WM_COMMAND_FOR_HOOK: u32 = WM_APP + 7;
/// Message that takes the hooks off (`wparam` 0) or puts them on again (`wparam` 1).
const WM_HOOKS_FOR_HOOK: u32 = WM_APP + 8;
/// Message the hub posts to a shared watcher after its hooks were put in again: [`Event::Resync`].
pub(super) const WM_RESYNC: u32 = WM_APP + 10;

/// How long [`WinEventWatcher::stop`] waits for the thread before it lets go of it (the thread ends by itself as soon
/// as its handler returns).
const STOP_WAIT: Duration = Duration::from_secs(2);
/// How often, and how far apart, `stop` tries to post `WM_QUIT` to a thread whose queue is full.
const QUIT_TRIES: u32 = 20;
const QUIT_RETRY: Duration = Duration::from_millis(5);

/// Posts `command` to the hook thread `thread_id` (what [`WinEventWatcher::post`] does, for a
/// thread that only has the id: the animation clock). False when the thread has no message queue, or its queue is full.
pub fn post_command(thread_id: u32, command: usize) -> bool {
    // SAFETY: a plain call with values only; it fails when the thread is gone.
    unsafe { PostThreadMessageW(thread_id, WM_COMMAND_FOR_HOOK, WPARAM(command), LPARAM(0)) }
        .is_ok()
}

/// What `stop` does with a thread: posting `WM_QUIT` failed `tries` times (a full queue is drained by the thread, which
/// also sees the stop flag after each message it handles), so only wait for an exit that can still come.
fn quit_retry_wanted(posted: bool, tries_made: u32) -> bool {
    !posted && tries_made < QUIT_TRIES
}

/// Owns the hook thread. Dropping it unhooks and joins (waiting [`STOP_WAIT`] at most).
pub struct WinEventWatcher {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
    /// A [`Scope::Shared`] watcher: how it is put in and out of the hub's hearing.
    control: Option<Control>,
    /// `stop` asked the thread to end: it checks after every message, so a full queue (where `WM_QUIT` cannot be
    /// posted) does not keep it alive.
    quit: Arc<AtomicBool>,
    /// Disconnects when the thread ends (the thread owns the sender): the wait of `stop` without polling.
    ended: mpsc::Receiver<()>,
    /// Counters; see [`EventStats`] for what they mean for a [`Scope::Shared`] watcher.
    pub stats: Arc<EventStats>,
}

impl WinEventWatcher {
    /// Starts the thread, installs the hooks and calls `make_handler` on the new thread to build
    /// the handler (so it may own thread-bound state, such as DWM thumbnails). Returns when the
    /// hooks are in.
    pub fn start<H, F>(make_handler: F) -> Result<Self>
    where
        H: FnMut(Event) + 'static,
        F: FnOnce() -> Result<H> + Send + 'static,
    {
        Self::start_scoped(Scope::All, make_handler)
    }

    /// [`WinEventWatcher::start`] with a choice of which windows are heard ([`Scope`]).
    pub fn start_scoped<H, F>(scope: Scope, make_handler: F) -> Result<Self>
    where
        H: FnMut(Event) + 'static,
        F: FnOnce() -> Result<H> + Send + 'static,
    {
        Self::start_in(scope, None, make_handler)
    }

    /// [`WinEventWatcher::start_scoped`] with the hub a [`Scope::Shared`] watcher listens to (`None`: the process's).
    pub(super) fn start_in<H, F>(
        scope: Scope,
        hub: Option<Arc<EventHub>>,
        make_handler: F,
    ) -> Result<Self>
    where
        H: FnMut(Event) + 'static,
        F: FnOnce() -> Result<H> + Send + 'static,
    {
        let hub = match scope {
            Scope::Shared { .. } => Some(match hub {
                Some(hub) => hub,
                None => super::win_event_hub::shared()?,
            }),
            _ => None,
        };
        let stats = Arc::new(EventStats::default());
        let thread_stats = stats.clone();
        let quit = Arc::new(AtomicBool::new(false));
        let thread_quit = quit.clone();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(u32, Option<Control>)>>();
        let (ended_tx, ended) = mpsc::channel::<()>();
        let thread = thread::Builder::new()
            .name("win-events".into())
            .spawn(move || {
                // Dropped when the thread ends, after the handler is gone.
                let _ended = ended_tx;
                match (scope, hub) {
                    (Scope::Shared { skip_process }, Some(hub)) => {
                        shared_thread(
                            skip_process,
                            hub,
                            make_handler,
                            thread_stats,
                            thread_quit,
                            ready_tx,
                        );
                    }
                    _ => hook_thread(scope, make_handler, thread_stats, thread_quit, ready_tx),
                }
            })
            .map_err(BackdropError::Thread)?;
        let (thread_id, control) = ready_rx
            .recv()
            .map_err(|_| BackdropError::Missing("the hook thread ended early"))??;
        Ok(Self {
            thread_id,
            thread: Some(thread),
            control,
            quit,
            ended,
            stats,
        })
    }

    /// Sends a command to the handler, on the hook thread. False (and counted in [`EventStats::failed_posts`]) when
    /// the message could not be posted: the thread's queue is full or the thread is gone. The caller decides what to do
    /// about a command that did not arrive.
    pub fn post(&self, command: usize) -> bool {
        let posted = post_command(self.thread_id, command);
        if !posted && self.stats.post_failed() {
            log::warn!("win events: command {command} could not be posted to the watcher thread (queue full or gone)");
        }
        posted
    }

    /// Takes the hooks off (`false`) or puts them on again (`true`). With the hooks off the thread has nothing to wake
    /// for: a mirror that is suspended (a fullscreen app) does not look at window events, so it should not be woken by
    /// them. A [`Scope::All`] watcher does it on its own thread, in order with the commands posted before and after.
    /// A [`Scope::Shared`] one leaves or enters the hub's hearing at once, *not* in order with its commands (the
    /// process's hooks go with the last watcher that was in, and come back on the hub thread a moment later: the hub
    /// then posts [`Event::Resync`] to every active watcher); events already posted to it are dropped by the handler's
    /// own pause. A [`Scope::Foreground`] one ignores it.
    pub fn set_hooks(&self, on: bool) {
        if let Some(control) = &self.control {
            control.set_active(on);
            return;
        }
        // SAFETY: a plain call with values only; it fails when the thread is gone.
        let posted = unsafe {
            PostThreadMessageW(
                self.thread_id,
                WM_HOOKS_FOR_HOOK,
                WPARAM(usize::from(on)),
                LPARAM(0),
            )
        };
        if posted.is_err() && self.stats.post_failed() {
            log::warn!("win events: the hooks switch could not be posted to the watcher thread (queue full or gone)");
        }
    }

    /// Asks the thread to end and waits at most `wait` for it. True when it ended (and was joined) or there was none.
    /// On false the watcher still owns the thread: it ends by itself once its handler returns, and a later call can
    /// join it. Never waits for longer than `wait`, whatever state the thread's queue is in.
    pub fn stop_within(&mut self, wait: Duration) -> bool {
        if self.thread.is_none() {
            return true;
        }
        // The thread checks this after every message: when `WM_QUIT` cannot be posted (a full queue) the messages that
        // fill it wake the thread, which then sees the flag.
        self.quit.store(true, Ordering::Release);
        let mut tries = 0;
        loop {
            // SAFETY: a plain call with values only.
            let posted =
                unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) }
                    .is_ok();
            tries += 1;
            if !quit_retry_wanted(posted, tries) {
                break;
            }
            if self.ended_within(QUIT_RETRY) {
                break;
            }
        }
        if !self.ended_within(wait) {
            return false;
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        true
    }

    /// Whether the thread ended within `wait` (its sender dropped).
    fn ended_within(&self, wait: Duration) -> bool {
        matches!(
            self.ended.recv_timeout(wait),
            Err(mpsc::RecvTimeoutError::Disconnected)
        )
    }

    /// Unhooks and joins the thread, for at most [`STOP_WAIT`]: a thread that does not end by then (its handler is stuck)
    /// is let go, to end by itself. Safe to call twice.
    pub fn stop(&mut self) {
        if !self.stop_within(STOP_WAIT) {
            log::warn!("win events: the watcher thread did not end in {STOP_WAIT:?}; it is left to end by itself");
            // Dropping the handle detaches the thread.
            self.thread = None;
        }
    }
}

impl Drop for WinEventWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The thread of a [`Scope::Shared`] watcher: no hooks, only a message loop. It is in the hub's hearing before the
/// handler is built (the first window list of a tracker), so an event between the list and the first message is
/// queued and not lost.
fn shared_thread<H, F>(
    skip_process: Option<u32>,
    hub: Arc<EventHub>,
    make_handler: F,
    stats: Arc<EventStats>,
    quit: Arc<AtomicBool>,
    ready: mpsc::Sender<Result<(u32, Option<Control>)>>,
) where
    H: FnMut(Event) + 'static,
    F: FnOnce() -> Result<H>,
{
    // A thread has no message queue until it asks for a message: the hub posts to it from here on.
    let mut msg = MSG::default();
    // SAFETY: `msg` is a live local the call writes into.
    let _ = unsafe { PeekMessageW(&mut msg, None, WM_APP, WM_APP, PM_NOREMOVE) };
    // SAFETY: no preconditions.
    let thread_id = unsafe { GetCurrentThreadId() };
    let subscription = match hub.subscribe(thread_id, skip_process, stats.clone()) {
        Ok(s) => s,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let handler = match make_handler() {
        Ok(h) => h,
        Err(e) => {
            drop(subscription);
            let _ = ready.send(Err(e));
            return;
        }
    };
    STATE.with(|s| *s.borrow_mut() = Some((Box::new(handler), stats)));
    let intake = subscription.intake();
    let _ = ready.send(Ok((thread_id, Some(subscription.control()))));
    let deliver = |event: Event| {
        STATE.with(|s| {
            if let Ok(mut s) = s.try_borrow_mut() {
                if let Some((handler, stats)) = s.as_mut() {
                    if matches!(event, Event::Window { .. }) {
                        stats.callbacks.fetch_add(1, Ordering::Relaxed);
                        stats.delivered.fetch_add(1, Ordering::Relaxed);
                    }
                    handler(event);
                }
            }
        });
    };
    // SAFETY: `msg` is a live local the call writes into.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        if quit.load(Ordering::Acquire) {
            break;
        }
        if !msg.hwnd.0.is_null() {
            // SAFETY: `msg` was filled by `GetMessageW`.
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            continue;
        }
        let event = if msg.message == WM_COMMAND_FOR_HOOK {
            Some(Event::Command(msg.wParam.0))
        } else if msg.message == WM_RESYNC {
            Some(Event::Resync)
        } else {
            Kind::from_message(msg.message).map(|kind| Event::Window {
                kind,
                hwnd: msg.wParam.0 as isize,
                at: msg.lParam.0 as i64,
            })
        };
        // A message of the hub leaves the queue (the count the hub caps), whatever the handler does with it.
        let from_hub = matches!(event, Some(Event::Window { .. } | Event::Resync));
        let resync_due = if from_hub {
            intake.received()
        } else {
            intake.resync_due()
        };
        if let Some(event) = event {
            deliver(event);
        }
        // The queue dropped events while it was full and has drained: read the windows again, once.
        if resync_due && !matches!(event, Some(Event::Resync)) {
            deliver(Event::Resync);
        }
    }
    // Out of the hub's hearing before anything is dropped: the thread id may be reused once this thread is gone.
    drop(subscription);
    // Dropping the handler on this thread (it may own DWM thumbnails).
    STATE.with(|s| *s.borrow_mut() = None);
}

fn hook_thread<H, F>(
    scope: Scope,
    make_handler: F,
    stats: Arc<EventStats>,
    quit: Arc<AtomicBool>,
    ready: mpsc::Sender<Result<(u32, Option<Control>)>>,
) where
    H: FnMut(Event) + 'static,
    F: FnOnce() -> Result<H>,
{
    let handler = match make_handler() {
        Ok(h) => h,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    STATE.with(|s| *s.borrow_mut() = Some((Box::new(handler), stats)));
    let all_ranges = ALL_RANGES;
    let ranges: &[(u32, u32)] = match scope {
        Scope::All => &all_ranges,
        Scope::Foreground => &all_ranges[..1],
        // Never here (a shared watcher has `shared_thread`).
        Scope::Shared { .. } => &[],
    };
    let install = || -> Vec<HWINEVENTHOOK> {
        ranges
            .iter()
            .map(|&(lo, hi)| {
                // SAFETY: `on_win_event` has the `WINEVENTPROC` signature and only touches this
                // thread's `STATE`; out-of-context hooks run it from this thread's message loop.
                unsafe {
                    SetWinEventHook(
                        lo,
                        hi,
                        None,
                        Some(on_win_event),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT,
                    )
                }
            })
            .collect()
    };
    let mut hooks = install();
    let unhook = |hooks: &[HWINEVENTHOOK]| {
        unhook_all(hooks);
        if let Some(f) = FOLLOW.with(|f| f.borrow_mut().take()) {
            unhook_all(&f.hooks);
        }
        FOLLOW_MODE.with(|m| m.set(false));
    };
    if hooks.iter().any(|h| h.0.is_null()) {
        unhook(&hooks);
        STATE.with(|s| *s.borrow_mut() = None);
        let _ = ready.send(Err(BackdropError::Unsupported("SetWinEventHook failed")));
        return;
    }
    if scope == Scope::Foreground {
        FOLLOW_MODE.with(|m| m.set(true));
        // SAFETY: no preconditions.
        follow_window(unsafe { GetForegroundWindow() });
    }
    // SAFETY: no preconditions.
    let _ = ready.send(Ok((unsafe { GetCurrentThreadId() }, None)));
    let mut msg = MSG::default();
    // `GetMessageW` returns 0 on WM_QUIT and -1 on error: both end the loop.
    // SAFETY: `msg` is a live local the call writes into.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        if quit.load(Ordering::Acquire) {
            break;
        }
        if msg.hwnd.0.is_null() && msg.message == WM_COMMAND_FOR_HOOK {
            STATE.with(|s| {
                if let Ok(mut s) = s.try_borrow_mut() {
                    if let Some((handler, _)) = s.as_mut() {
                        handler(Event::Command(msg.wParam.0));
                    }
                }
            });
            continue;
        }
        if msg.hwnd.0.is_null() && msg.message == WM_HOOKS_FOR_HOOK {
            // A foreground-scoped watcher follows one thread and has no use for this.
            if scope == Scope::All {
                if msg.wParam.0 == 0 {
                    unhook_all(&hooks);
                    hooks.clear();
                } else if hooks.len() < ranges.len() {
                    // Off, or only some hooks stayed after a failed install: whole set again.
                    unhook_all(&hooks);
                    hooks = install();
                    hooks.retain(|h| !h.0.is_null());
                    if hooks.len() < ranges.len() {
                        // Kept short on purpose: the next `set_hooks(true)` tries again.
                        log::warn!("win events: the hooks could not be put on again; window events are lost");
                    }
                }
            }
            continue;
        }
        // SAFETY: `msg` was filled by `GetMessageW`.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    unhook(&hooks);
    // Dropping the handler on this thread (it may own DWM thumbnails).
    STATE.with(|s| *s.borrow_mut() = None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_map_to_kinds() {
        assert_eq!(Kind::from_event(EVENT_OBJECT_SHOW), Some(Kind::Show));
        assert_eq!(
            Kind::from_event(EVENT_OBJECT_LOCATIONCHANGE),
            Some(Kind::Location)
        );
        assert_eq!(Kind::from_event(EVENT_OBJECT_REORDER), Some(Kind::Reorder));
        assert_eq!(Kind::from_event(0x8005), None);
    }

    #[test]
    fn only_a_location_change_or_a_move_size_event_leaves_the_window_list_alone() {
        assert!(Kind::Reorder.is_structural());
        assert!(Kind::Show.is_structural());
        assert!(Kind::Foreground.is_structural());
        assert!(!Kind::Location.is_structural());
        assert!(!Kind::MoveSizeStart.is_structural());
        assert!(!Kind::MoveSizeEnd.is_structural());
    }

    #[test]
    fn the_hook_thread_starts_takes_a_command_and_stops() {
        let (tx, rx) = mpsc::channel();
        let mut watcher = WinEventWatcher::start(move || {
            Ok(move |event: Event| {
                if let Event::Command(c) = event {
                    let _ = tx.send(c);
                }
            })
        })
        .expect("hook thread");
        watcher.post(7);
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)), Ok(7));
        watcher.stop();
        watcher.stop();
    }

    #[test]
    fn the_hooks_can_go_off_and_on_again_between_commands_and_the_thread_still_stops() {
        let (tx, rx) = mpsc::channel();
        let mut watcher = WinEventWatcher::start(move || {
            Ok(move |event: Event| {
                if let Event::Command(c) = event {
                    let _ = tx.send(c);
                }
            })
        })
        .expect("hook thread");
        // Commands and hook switches arrive in the order they were posted.
        watcher.post(1);
        watcher.set_hooks(false);
        watcher.set_hooks(false);
        watcher.post(2);
        watcher.set_hooks(true);
        watcher.set_hooks(true);
        watcher.post(3);
        let wait = std::time::Duration::from_secs(5);
        assert_eq!(
            (
                rx.recv_timeout(wait),
                rx.recv_timeout(wait),
                rx.recv_timeout(wait)
            ),
            (Ok(1), Ok(2), Ok(3))
        );
        // Off at the end: the thread still ends.
        watcher.set_hooks(false);
        watcher.stop();
    }

    #[test]
    fn a_foreground_scoped_watcher_starts_takes_a_command_and_stops() {
        let (tx, rx) = mpsc::channel();
        let mut watcher = WinEventWatcher::start_scoped(Scope::Foreground, move || {
            Ok(move |event: Event| {
                if let Event::Command(c) = event {
                    let _ = tx.send(c);
                }
            })
        })
        .expect("hook thread");
        watcher.post(9);
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)), Ok(9));
        watcher.stop();
    }

    /// `cargo test -p dbb-win --lib -- --ignored --nocapture what_idle_hook_threads_cost`: what the WinEvent threads of
    /// N sources cost while nothing of ours happens, N = 1, 2, 3, 8 s each, with a handler that only counts. Two
    /// designs, one after the other: a hook thread of its own per source (`Scope::All`, the design before the hub) and
    /// the shared hub (`Scope::Shared`: one hook thread, the sources only hear the top-level window events it posts).
    /// The total is every thread of the run (the hub's too). The desktop is whatever it is (other programs' window
    /// events are what wakes them), so it is a reading, not a gate. Needs no window, no GPU and no input. The real
    /// tracker's handler costs more per event than this counter (a structural event is an `EnumWindows` and a diff)
    /// and is paid by every tracker in both designs.
    #[test]
    #[ignore = "measurement; reads the window events of the desktop it runs on for about a minute"]
    fn what_idle_hook_threads_cost() {
        use std::sync::atomic::AtomicU64;
        use windows::Win32::{
            Foundation::CloseHandle,
            System::{
                Threading::{OpenThread, THREAD_QUERY_LIMITED_INFORMATION},
                WindowsProgramming::QueryThreadCycleTime,
            },
        };
        let cycles_of = |thread_id: u32| -> u64 {
            let mut cycles = 0u64;
            // SAFETY: plain calls; the handle is closed again, the out pointer is a live local.
            unsafe {
                if let Ok(h) = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, thread_id) {
                    let _ = QueryThreadCycleTime(h, &mut cycles);
                    let _ = CloseHandle(h);
                }
            }
            cycles
        };
        let seconds = std::env::var("DBB_IDLE_SECONDS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(8u64);
        // `DBB_SYNTH_EVENTS=<per second>`: a window of ours that moves that many times a second (a location change of a
        // top-level window each, and a hide and a show every tenth), for a desktop that happens to be quiet. The same
        // load for every run, so the designs can be compared; not the load of a real busy desktop (no pointer or caret
        // events).
        // `DBB_SYNTH_NOISE=<per second>` adds events that the hub's filter drops (a child window that moves: the stand-in
        // for the pointer and caret events, which are most of a real desktop's callbacks).
        let synth = std::env::var("DBB_SYNTH_EVENTS")
            .ok()
            .and_then(|s| s.parse::<u64>().ok());
        let noise = std::env::var("DBB_SYNTH_NOISE")
            .ok()
            .and_then(|s| s.parse::<u64>().ok());
        let stop_synth = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let synth_thread = synth.map(|rate| {
            let stop = stop_synth.clone();
            let tick_rate = noise.unwrap_or(rate).max(rate).max(1);
            std::thread::spawn(move || {
                use windows::{
                    core::w,
                    Win32::UI::WindowsAndMessaging::{
                        CreateWindowExW, DestroyWindow, SetWindowPos, ShowWindow, SWP_NOACTIVATE,
                        SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE,
                        WS_CHILD, WS_VISIBLE,
                    },
                };
                let region = crate::backdrop::geometry::Region {
                    x: 0,
                    y: 0,
                    w: 64,
                    h: 32,
                };
                let window =
                    crate::backdrop::mirror_window::create_hidden_window(region).expect("a window");
                // SAFETY: a plain call; the parent is the window made above.
                let child = unsafe {
                    CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        w!("STATIC"),
                        w!(""),
                        WS_CHILD | WS_VISIBLE,
                        0,
                        0,
                        8,
                        8,
                        Some(window),
                        None,
                        None,
                        None,
                    )
                }
                .expect("a child window");
                let every = (tick_rate / rate.max(1)).max(1);
                let mut n = 0u64;
                while !stop.load(Ordering::Relaxed) {
                    // SAFETY: plain calls on the windows made above, on this thread.
                    unsafe {
                        if n.is_multiple_of(every) {
                            let _ = SetWindowPos(
                                window,
                                None,
                                -30000 + (n % 50) as i32,
                                -30000,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                            );
                            if (n / every) % 10 == 9 {
                                let _ = ShowWindow(window, SW_HIDE);
                                let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
                            }
                        } else {
                            let _ = SetWindowPos(
                                child,
                                None,
                                (n % 20) as i32,
                                0,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                            );
                        }
                    }
                    n += 1;
                    std::thread::sleep(std::time::Duration::from_micros(1_000_000 / tick_rate));
                }
                // SAFETY: made above on this thread.
                let _ = unsafe { DestroyWindow(window) };
            })
        });
        for shared in [false, true] {
            for count in [1usize, 2, 3] {
                // A private hub per run, so that its thread is the only one and is counted.
                let hub = shared.then(|| EventHub::start().expect("hub"));
                let scope = if shared {
                    Scope::Shared { skip_process: None }
                } else {
                    Scope::All
                };
                let counters: Vec<Arc<AtomicU64>> =
                    (0..count).map(|_| Arc::new(AtomicU64::new(0))).collect();
                let mut watchers = Vec::new();
                for c in &counters {
                    let c = c.clone();
                    watchers.push(
                        WinEventWatcher::start_in(scope, hub.clone(), move || {
                            Ok(move |event: Event| {
                                if matches!(event, Event::Window { .. }) {
                                    c.fetch_add(1, Ordering::Relaxed);
                                }
                            })
                        })
                        .expect("hook thread"),
                    );
                }
                let mut threads: Vec<u32> = watchers.iter().map(|w| w.thread_id).collect();
                threads.extend(hub.as_ref().map(|h| h.thread_id()));
                // Let the hooks settle (the first thread of a process loads the accessibility DLLs), then read.
                std::thread::sleep(std::time::Duration::from_secs(2));
                let before: Vec<u64> = threads.iter().map(|&t| cycles_of(t)).collect();
                let events_before: Vec<u64> =
                    counters.iter().map(|c| c.load(Ordering::Relaxed)).collect();
                let callbacks_before: Vec<u64> = watchers
                    .iter()
                    .map(|w| w.stats.callbacks.load(Ordering::Relaxed))
                    .collect();
                let all_callbacks = || callback_counts().iter().map(|c| c.1).sum::<u64>();
                let all_before = all_callbacks();
                std::thread::sleep(std::time::Duration::from_secs(seconds));
                let after: Vec<u64> = threads.iter().map(|&t| cycles_of(t)).collect();
                let per_second = |n: u64| n as f64 / seconds as f64;
                let mut total = 0.0;
                for (i, &thread) in threads.iter().enumerate() {
                    let mcycles = (after[i] - before[i]) as f64 / 1e6 / seconds as f64;
                    total += mcycles;
                    let name = if i < count {
                        format!("source {i}")
                    } else {
                        "hub".into()
                    };
                    let (events, callbacks) = match counters.get(i) {
                        Some(c) => (
                            per_second(c.load(Ordering::Relaxed) - events_before[i]),
                            per_second(
                                watchers[i].stats.callbacks.load(Ordering::Relaxed)
                                    - callbacks_before[i],
                            ),
                        ),
                        // The hub's callbacks are the process's (nothing else has hooks in this run).
                        None => (0.0, per_second(all_callbacks() - all_before)),
                    };
                    eprintln!(
                        "  {} {count}: {name} (thread {thread}): {callbacks:.0} wake-ups/s, {events:.1} window events/s, {mcycles:.2} Mcycles/s",
                        if shared { "shared hub," } else { "own hooks," }
                    );
                }
                eprintln!(
                    "{} x{count}: total {total:.2} Mcycles/s",
                    if shared { "shared hub" } else { "own hooks" }
                );
                for w in &mut watchers {
                    w.stop();
                }
            }
        }
        stop_synth.store(true, Ordering::Relaxed);
        if let Some(t) = synth_thread {
            let _ = t.join();
        }
    }

    #[test]
    fn a_quit_is_posted_again_only_while_it_can_still_come_through() {
        assert!(!quit_retry_wanted(true, 1), "posted: done");
        assert!(
            quit_retry_wanted(false, 1),
            "a full queue: the thread drains it, try again"
        );
        assert!(!quit_retry_wanted(false, QUIT_TRIES), "never for ever");
    }

    /// A watcher of `scope` whose handler blocks on its first command until `release` is sent; `entered` says it did.
    fn stuck_watcher(
        scope: Scope,
        hub: Option<Arc<EventHub>>,
    ) -> (WinEventWatcher, mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (entered_tx, entered) = mpsc::channel();
        let (release, release_rx) = mpsc::channel::<()>();
        let watcher = WinEventWatcher::start_in(scope, hub, move || {
            Ok(move |event: Event| {
                if let Event::Command(1) = event {
                    let _ = entered_tx.send(());
                    let _ = release_rx.recv();
                }
            })
        })
        .expect("watcher");
        (watcher, entered, release)
    }

    /// A handler that does not return (and a thread queue that the UI thread has filled) must not make `stop` wait for
    /// ever: `WM_QUIT` cannot be posted, the failures are counted, `stop_within` gives up after its time, and the thread
    /// ends by itself (the stop flag) as soon as the handler returns.
    fn stop_with_a_stuck_handler_and_a_full_queue(scope: Scope, hub: Option<Arc<EventHub>>) {
        let (mut watcher, entered, release) = stuck_watcher(scope, hub);
        assert!(watcher.post(1));
        entered
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the handler is stuck in the command");
        // The queue limit of a thread is 10,000 messages.
        let mut posted = 0;
        while posted < 20_000 && watcher.post(2) {
            posted += 1;
        }
        assert!(
            posted < 20_000,
            "the queue of a thread that does not read is limited"
        );
        assert!(
            watcher.stats.failed_posts.load(Ordering::Relaxed) >= 1,
            "the failed post is counted"
        );
        let started = std::time::Instant::now();
        assert!(
            !watcher.stop_within(Duration::from_millis(100)),
            "the thread cannot end while its handler is stuck"
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "and stop did not wait for it"
        );
        // The handler returns: the thread sees the flag at its next message, though the queue is still full.
        release.send(()).expect("release");
        assert!(
            watcher.stop_within(Duration::from_secs(5)),
            "the thread ended by itself"
        );
    }

    #[test]
    fn stop_does_not_wait_for_ever_on_a_stuck_hook_thread_with_a_full_queue() {
        stop_with_a_stuck_handler_and_a_full_queue(Scope::All, None);
    }

    #[test]
    fn stop_does_not_wait_for_ever_on_a_stuck_shared_thread_with_a_full_queue() {
        let hub = EventHub::start().expect("hub");
        stop_with_a_stuck_handler_and_a_full_queue(Scope::Shared { skip_process: None }, Some(hub));
    }

    #[test]
    fn a_stop_that_gave_up_can_be_finished_by_a_later_one() {
        let (mut watcher, entered, release) = stuck_watcher(Scope::All, None);
        watcher.post(1);
        entered.recv_timeout(Duration::from_secs(5)).expect("stuck");
        assert!(!watcher.stop_within(Duration::from_millis(50)));
        // A second call can still join it once it ends.
        release.send(()).expect("release");
        assert!(watcher.stop_within(Duration::from_secs(5)));
        assert!(watcher.stop_within(Duration::ZERO), "nothing left to stop");
    }

    #[test]
    fn callback_slots_keep_system_and_object_events_apart() {
        assert_ne!(
            callback_slot(EVENT_SYSTEM_FOREGROUND),
            callback_slot(0x8003)
        );
        assert_eq!(callback_slot(EVENT_OBJECT_LOCATIONCHANGE), 32 + 0x0B);
        assert!(callback_slot(EVENT_OBJECT_UNCLOAKED) < 64);
    }

    #[test]
    fn a_handler_that_fails_to_build_is_an_error() {
        let result = WinEventWatcher::start(|| -> Result<fn(Event)> {
            Err(BackdropError::Unsupported("test"))
        });
        assert!(matches!(result, Err(BackdropError::Unsupported("test"))));
    }
}
