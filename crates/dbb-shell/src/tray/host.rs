//! The Win32 side of the tray host (docs/shell-design.md 6.5, option T1): a thread that owns a top-level window of class
//! `Shell_TrayWnd`, answers the apps' `Shell_NotifyIcon` calls (`WM_COPYDATA`) before explorer's taskbar does, keeps the
//! icons in the model, and hands every call on to explorer's own window so explorer's tray stays consistent.
//!
//! * **Own thread.** An app waits in its `Shell_NotifyIcon` call until we answer, and we wait for explorer (up to
//!   [`FORWARD_TIMEOUT_MS`]). That never happens on the UI thread: the host's thread has the window and its message loop;
//!   the UI is woken through `msgs::post_tray` (coalesced) and reads copies of the model.
//! * **Asynchronous life.** [`spawn`] returns at once. The thread tells the UI when its window exists
//!   ([`EV_READY`]) and when it is gone ([`EV_ENDED`], also after a panic and when it ended on its own), with
//!   `msgs::post_tray_host`; nothing on the UI thread waits for it (except the end of the process, bounded).
//! * **Only we stop the host.** The loop ends on the thread's own `WM_QUIT` ([`HostHandle::close`]), never on a window message:
//!   a `WM_CLOSE` (or `WM_SYSCOMMAND`) another program sends to "the taskbar" is forwarded to explorer like the rest, and
//!   `WM_ENDSESSION` counts only after the system's `WM_QUERYENDSESSION`.
//! * **Explorer's window is found by process**, never by `FindWindow`: the `Shell_TrayWnd` owned by the process of the
//!   shell window. (`FindWindow` would return ours.)
//! * **Forwarding is bounded.** `SendMessageTimeout` lets the thread dispatch messages sent to it while it waits, so a call
//!   forwarded from inside a wait would nest. The first forward waits [`FORWARD_TIMEOUT_MS`]; one made while another is in
//!   progress is sent with `SMTO_BLOCK` (nothing more is dispatched meanwhile), with a shorter timeout for a tray call (the
//!   app repeats it) and the full one for an app bar call (nobody does), and a pathological depth is answered by us
//!   ([`forward_plan`]).
//! * **Order of the windows.** Apps look the taskbar up with `FindWindow`, which returns the first match in z-order. Our
//!   window is topmost like explorer's and is put above it when the host starts, and again whenever the desktop reports a
//!   z-order change (`EVENT_OBJECT_REORDER`, one hook on this thread, handled a few milliseconds later by one timer and
//!   rate-limited), plus two one-shot checks after the broadcast. The wake-ups of the hook are counted ([`Counters`]).
//! * **Explorer restarts while we host.** `TaskbarCreated` reaches our window too: the window is raised at once, explorer's
//!   window is looked up again, and one timer later the window is raised again and `TaskbarCreated` is posted once more to
//!   the other programs (they re-added their icons to explorer's new taskbar first). It cannot loop: the broadcast skips this
//!   process and the guard, and a gate allows one every [`RebroadcastGate::MIN_GAP_MS`].
//! * **Restore on every way out** ([`run_steps`]): the window is destroyed, the class unregistered and `TaskbarCreated` is
//!   posted to the other programs' windows (apps then add their icons to explorer again) when the loop ends, on a panic
//!   that unwinds, and on `WM_ENDSESSION`. A process that dies outright is covered by the guard (`DBB_TRAY_HOSTING`).
//! * **The broadcast skips this process and the guard**: the UI would register its app bars again, and the guard would
//!   take it for a new explorer and sweep. (`HWND_BROADCAST` reaches both.)
//! * **Dead apps.** A process of an icon is waited on (`RegisterWaitForSingleObject`, one wait per process, an event); when
//!   it ends, its icons go (the message is believed only when the process handle is signalled), and the wait goes with the
//!   last icon of the process. A window that goes away while its process lives is found the next time the UI reads the icons
//!   (`IsWindow`).
//!
//! Everything that touches untrusted data goes through `dbb_win::tray::payload::parse`; this file copies the bytes out of
//! the `COPYDATASTRUCT` (size capped first, and only for a tray message) and calls the pure code.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use dbb_win::tray::payload::{self, Packet, NIF_ICON, NIM_ADD, NIM_MODIFY};
use dbb_win::tray::policy;
use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, E_ACCESSDENIED, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT,
    WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    GetCurrentThreadId, OpenProcess, RegisterWaitForSingleObject, UnregisterWaitEx,
    WaitForSingleObject, PROCESS_SYNCHRONIZE, WORKER_THREAD_FLAGS,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows, FindWindowW,
    GetDesktopWindow, GetMessageW, GetWindowThreadProcessId, InSendMessageEx, IsWindow, KillTimer,
    PostMessageW, PostQuitMessage, PostThreadMessageW, RegisterClassExW, RegisterWindowMessageW,
    SendMessageTimeoutW, SetTimer, SetWindowPos, TranslateMessage, UnregisterClassW, HWND_MESSAGE,
    HWND_TOPMOST, MSG, SMTO_ABORTIFHUNG, SMTO_BLOCK, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    WM_APP, WM_CLOSE, WM_DESTROY, WM_ENDSESSION, WM_QUERYENDSESSION, WM_QUIT, WM_TIMER,
    WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use super::icons::{self, Cache};

/// The class every app looks the taskbar up by.
pub const CLASS: &str = "Shell_TrayWnd";
/// `COPYDATASTRUCT.dwData` of a tray message (confirmed live: assumption A1 of the S3 spike).
const DW_DATA_TRAY: usize = 1;
/// Timeout of one forwarded message. Our thread waits meanwhile (the app that called waits for us), so it is short.
const FORWARD_TIMEOUT_MS: u32 = 2000;
/// Timeout of a *tray* forward made while another one is in progress (the thread cannot do anything else meanwhile; a lost
/// icon update is repaired by the app's next call). Other payloads (app bar calls) keep the full timeout even then: a
/// `ABM_NEW` or `ABM_SETPOS` that times out is a bar that silently does not reserve its strip.
const NESTED_TIMEOUT_MS: u32 = 500;
/// Longest the end of the process waits for the thread to end: the worst case is a forward that waits
/// [`FORWARD_TIMEOUT_MS`] with another one nested in it (an app bar call, full timeout too), and a margin. A thread that
/// waits for a stalled explorer ends right after its waits are over.
pub const STOP_WAIT: Duration = Duration::from_millis(4500);
const _: () = assert!(STOP_WAIT.as_millis() > (FORWARD_TIMEOUT_MS * MAX_FORWARD_DEPTH) as u128);
const _: () = assert!(NESTED_TIMEOUT_MS < FORWARD_TIMEOUT_MS);
/// A z-order event is handled this long after the first of a burst.
const RAISE_DEBOUNCE_MS: u32 = 25;
/// The two checks after the first broadcast (apps re-add their icons in the first fraction of a second).
const RAISE_AFTER_BROADCAST_MS: [u32; 2] = [60, 400];
/// After `TaskbarCreated` (explorer restarted) the broadcast is made again this long later: apps have re-added their icons
/// to the new taskbar by then, and our window is above it.
const REBROADCAST_AFTER_RESTART_MS: u32 = 400;
/// Process waits at most (one per process that owns an icon).
const MAX_WATCHES: usize = 256;
/// Parse failures written to the log before it goes quiet (the count is kept).
const MAX_PARSE_LOGS: u32 = 8;

const TIMER_RAISE: usize = 1;
const TIMER_RAISE_A: usize = 2;
const TIMER_RAISE_B: usize = 3;
const TIMER_RESTART: usize = 4;
/// Posted to our window by the wait of a process that ended: `wParam` = its pid. (Any process can post it too: it is only
/// believed when the process handle is signalled.)
const WM_APP_PROCESS_EXIT: u32 = WM_APP + 1;

/// `msgs::post_tray_host` events: the host's window exists.
pub const EV_READY: u32 = 1;
/// The host's thread is done: the window is gone, the class unregistered, the apps told. Also posted when the thread ended
/// on its own (a `WM_QUIT` we did not ask for, a panic, a window that could not be made).
pub const EV_ENDED: u32 = 2;

/// The host window, for the callbacks of other threads (the process waits, the WinEvent hook).
static HOST_HWND: AtomicIsize = AtomicIsize::new(0);
/// The debounce timer of the z-order check is armed.
static RAISE_ARMED: AtomicBool = AtomicBool::new(false);
/// The id of the registered message `TaskbarCreated` (0 until the first host is made).
static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);
/// The host's thread (0 when none), for a panic caught on another thread (the process wait's callback): it ends the loop.
static HOST_TID: AtomicU32 = AtomicU32::new(0);

/// Runs `f`, a body of a callback the system calls (a panic must not unwind into it: that aborts the process). A panic is
/// logged and ends the host's loop (`WM_QUIT` to its thread: the window is destroyed and the apps told, as for any end); the
/// callback answers `on_panic`.
fn guarded<R>(what: &str, on_panic: R, f: impl FnOnce() -> R) -> R {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(_) => {
            log::error!("tray host: panic in {what}; the host ends");
            let tid = HOST_TID.load(Ordering::SeqCst);
            if tid != 0 {
                // SAFETY: a plain post to a thread id; a thread that is gone fails harmlessly.
                let _ = unsafe { PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0)) };
            }
            on_panic
        }
    }
}

/// Whether a `WM_ENDSESSION` (`ending`: its `wParam`) destroys the window, given whether the system asked first
/// (`asked`, the state set by `WM_QUERYENDSESSION`). A cancelled end (`wParam` 0) forgets the question, so a later bare
/// `WM_ENDSESSION(1)` from another program does not count; an end that is real consumes it.
fn end_session(asked: &mut bool, ending: bool) -> bool {
    let end = ending && *asked;
    *asked = false;
    end
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn hwnd_of(h: isize) -> HWND {
    HWND(h as *mut c_void)
}

fn raw(h: HWND) -> isize {
    h.0 as isize
}

fn pid_of(h: isize) -> u32 {
    let mut pid = 0u32;
    // SAFETY: `pid` outlives the call; an invalid handle gives 0.
    unsafe { GetWindowThreadProcessId(hwnd_of(h), Some(&mut pid)) };
    pid
}

/// Whether process `pid` still runs. A process that cannot be opened for waiting because access is denied (an elevated one)
/// is taken to live; one that does not exist (or whose handle is signalled) is gone.
pub fn process_alive(pid: u32) -> bool {
    // SAFETY: a plain call; the handle is closed below.
    match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
        Ok(h) => {
            let ended = process_has_ended(h);
            // SAFETY: opened above and not used again.
            let _ = unsafe { CloseHandle(h) };
            !ended
        }
        Err(e) => e.code() == E_ACCESSDENIED,
    }
}

/// The process handle `h` is signalled (the process ended).
fn process_has_ended(h: HANDLE) -> bool {
    // SAFETY: a poll (timeout 0) of a handle with `SYNCHRONIZE` access.
    let r = unsafe { WaitForSingleObject(h, 0) };
    r == WAIT_OBJECT_0
}

// --- the sequence of a host's life (pure: tested with a fake) ----------------------------------------------------------

/// What a host does, in the order [`run_steps`] calls them.
pub trait Steps {
    /// Makes the window (and what lives with it). Nothing exists when this fails.
    fn create(&mut self) -> Result<(), String>;
    /// A stop was asked for before the window was announced: the window is destroyed and nobody was told about it.
    fn cancelled(&self) -> bool {
        false
    }
    /// The window exists (the UI and the guard are told).
    fn ready(&mut self);
    /// Puts the window above explorer's in the z-order.
    fn raise(&mut self);
    /// Tells the other programs to add their icons again.
    fn broadcast(&mut self);
    /// Answers messages until the host is asked to end.
    fn pump(&mut self);
    /// Destroys the window and what lives with it.
    fn destroy(&mut self);
}

/// Create, announce, raise, broadcast, pump; then, however the pump ended (also a panic that unwinds), destroy and broadcast
/// again: apps go back to explorer. The second broadcast is after the window is gone, or they would add their icons to us
/// again. A stop asked for right after the start ends before the apps were told anything, so it tells them nothing either.
pub fn run_steps(steps: &mut impl Steps) -> Result<(), String> {
    steps.create()?;
    if steps.cancelled() {
        steps.destroy();
        return Ok(());
    }
    struct Restore<'a, S: Steps>(&'a mut S);
    impl<S: Steps> Drop for Restore<'_, S> {
        fn drop(&mut self) {
            self.0.destroy();
            self.0.broadcast();
        }
    }
    let guard = Restore(steps);
    guard.0.ready();
    guard.0.raise();
    guard.0.broadcast();
    guard.0.pump();
    Ok(())
}

/// Whether the window must be raised: apps would reach another `Shell_TrayWnd` first (`first`: what `FindWindow` returns,
/// 0 when none).
pub fn needs_raise(first: isize, ours: isize) -> bool {
    first != 0 && first != ours
}

/// At most [`RaiseLimiter::MAX`] raises in [`RaiseLimiter::WINDOW_MS`]: if explorer raises its window back every time (a
/// fight), the host stops raising for the rest of the window instead of spinning.
#[derive(Default)]
pub struct RaiseLimiter {
    times: VecDeque<u64>,
}

impl RaiseLimiter {
    pub const MAX: usize = 20;
    pub const WINDOW_MS: u64 = 2000;

    /// `now` in milliseconds. `true` and counted when one more raise is allowed.
    pub fn allow(&mut self, now: u64) -> bool {
        while self
            .times
            .front()
            .is_some_and(|t| now.saturating_sub(*t) >= Self::WINDOW_MS)
        {
            self.times.pop_front();
        }
        if self.times.len() >= Self::MAX {
            return false;
        }
        self.times.push_back(now);
        true
    }
}

/// How often the host tells the other programs `TaskbarCreated` after an explorer restart: a program that answers every
/// `TaskbarCreated` with one of its own cannot make the host answer in turn without end.
#[derive(Default)]
pub struct RebroadcastGate {
    last: Option<u64>,
}

impl RebroadcastGate {
    pub const MIN_GAP_MS: u64 = 5000;

    /// `now` in milliseconds. `true` (and remembered) when a broadcast may be made.
    pub fn allow(&mut self, now: u64) -> bool {
        if self
            .last
            .is_some_and(|l| now.saturating_sub(l) < Self::MIN_GAP_MS)
        {
            return false;
        }
        self.last = Some(now);
        true
    }
}

/// A window of process `pid` is told `TaskbarCreated` unless it is one of `skip`'s.
pub fn broadcast_target(pid: u32, skip: &[u32]) -> bool {
    !skip.contains(&pid)
}

/// How a call is forwarded to explorer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SendMode {
    /// `SMTO_BLOCK`: the thread dispatches nothing else while it waits.
    pub block: bool,
    pub timeout_ms: u32,
}

/// What to do with a call to forward.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForwardPlan {
    Send(SendMode),
    /// Too deep: the answer is ours (`TRUE` for what we hold, 0 for the rest).
    Answer,
}

/// Forwards in progress on the thread at most (the first, and one made inside its wait).
const MAX_FORWARD_DEPTH: u32 = 2;

/// What a forwarded message carries, as far as the timeout is concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Payload {
    /// A `Shell_NotifyIcon` call (`dwData` 1): a lost one is an icon update the app repeats on its next call.
    Tray,
    /// Anything else (an app bar call, another message): it is not repeated by anyone, so it gets the full time.
    Other,
}

impl Payload {
    /// The kind of a `WM_COPYDATA` with this `dwData`.
    pub fn of_copydata(dw_data: usize) -> Self {
        if dw_data == DW_DATA_TRAY {
            Self::Tray
        } else {
            Self::Other
        }
    }
}

/// How to forward a call when `depth` forwards are in progress on this thread. The first waits normally (and dispatches what
/// is sent to us meanwhile, or explorer, which may be sending to us, would deadlock with us); one made from inside that wait
/// blocks everything else, so waits do not stack: a tray call for a shorter time, any other payload (app bar calls, our own
/// bars registering again after `TaskbarCreated`) for the full time.
pub fn forward_plan(depth: u32, payload: Payload) -> ForwardPlan {
    match (depth, payload) {
        (0, _) => ForwardPlan::Send(SendMode {
            block: false,
            timeout_ms: FORWARD_TIMEOUT_MS,
        }),
        (d, Payload::Tray) if d < MAX_FORWARD_DEPTH => ForwardPlan::Send(SendMode {
            block: true,
            timeout_ms: NESTED_TIMEOUT_MS,
        }),
        (d, Payload::Other) if d < MAX_FORWARD_DEPTH => ForwardPlan::Send(SendMode {
            block: true,
            timeout_ms: FORWARD_TIMEOUT_MS,
        }),
        _ => ForwardPlan::Answer,
    }
}

thread_local! {
    static FORWARD_DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// One forward in progress on this thread, counted until it is dropped.
struct DepthGuard;

impl DepthGuard {
    fn depth() -> u32 {
        FORWARD_DEPTH.with(Cell::get)
    }

    fn enter() -> Self {
        FORWARD_DEPTH.with(|d| d.set(d.get() + 1));
        Self
    }
}

impl Drop for DepthGuard {
    fn drop(&mut self) {
        FORWARD_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

// --- the thread -----------------------------------------------------------------------------------------------------------

/// What starting a host needs.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Processes whose windows the `TaskbarCreated` broadcast leaves out besides this one (the guard).
    pub skip_pids: Vec<u32>,
    /// A private window class (tests): the window is a message-only window of that class, never forwards to explorer, never
    /// broadcasts, never touches the z-order. `None`: the real host, class `Shell_TrayWnd`.
    pub isolated_class: Option<String>,
    /// Tests: an isolated host forwards to this window instead of explorer's.
    pub forward_to: Option<isize>,
}

/// What the host's thread counts, for the log when it stops and for the owner's measurements (`DBB_TRACE` shows the hook's
/// wake-ups per second as `tray-reorder`).
#[derive(Debug, Default)]
pub struct Counters {
    /// Calls of the z-order hook: each one wakes the thread (the desktop's order changed, or another window's did).
    pub reorder_events: AtomicU32,
    /// Of those, the ones that were the desktop's own (the only ones that arm the check).
    pub reorder_desktop: AtomicU32,
    /// `SetWindowPos` raises that were made.
    pub raises: AtomicU32,
    /// Calls forwarded to explorer (waited for), of them made from inside another wait, and answered by us (too deep).
    pub forwards: AtomicU32,
    pub forwards_nested: AtomicU32,
    pub forwards_answered: AtomicU32,
    /// `TaskbarCreated` messages that reached the window (explorer restarted).
    pub restarts: AtomicU32,
    /// `WM_CLOSE` messages from other programs (forwarded, never obeyed).
    pub foreign_close: AtomicU32,
    /// `WM_APP_PROCESS_EXIT` messages that named a process that still runs (ignored).
    pub false_process_exit: AtomicU32,
}

/// What the handle and the thread share.
struct Shared {
    /// The window (0 until it exists).
    hwnd: AtomicIsize,
    /// The thread, once its message queue exists (0 before): `close` posts `WM_QUIT` to it.
    tid: AtomicU32,
    /// A stop was asked for (it may come before the window exists).
    close: AtomicBool,
    counters: Counters,
}

/// A running host: its thread and what it shares.
pub struct HostHandle {
    shared: Arc<Shared>,
    done: mpsc::Receiver<()>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl HostHandle {
    /// Asks the thread to end: it destroys its window, unregisters its class and posts `TaskbarCreated`, then tells the UI
    /// ([`EV_ENDED`]). Nothing waits here. A stop asked for before the window exists is carried out once it does (never an
    /// orphan host); one asked for after the thread ended does nothing.
    pub fn close(&self) {
        // The thread reads `close` after it stores `tid`, and this reads `tid` after it stores `close`: one of them sees the
        // other, so the stop is never lost.
        self.shared.close.store(true, Ordering::SeqCst);
        let tid = self.shared.tid.load(Ordering::SeqCst);
        if tid != 0 {
            // SAFETY: a plain post to a thread id; a thread that is gone fails harmlessly.
            let _ = unsafe { PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0)) };
        }
    }

    /// Waits for the thread to end, at most `wait`. `true` when it has. (The end of the process only.)
    pub fn wait(&mut self, wait: Duration) -> bool {
        let ended = !matches!(
            self.done.recv_timeout(wait),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        if ended {
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
        ended
    }

    /// The thread has run to its end. The UI normally hears of it through [`EV_ENDED`]; when that post was lost, this is how it
    /// finds out.
    pub fn finished(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| t.is_finished())
    }

    /// What the thread counted (the thread logs it at debug when it ends).
    #[cfg(test)]
    fn counters(&self) -> &Counters {
        &self.shared.counters
    }

    /// The window (0 until it exists).
    #[cfg(test)]
    fn hwnd(&self) -> isize {
        self.shared.hwnd.load(Ordering::SeqCst)
    }
}

/// Tells the UI the thread is done, whichever way it ends (a panic that unwinds included).
struct EndedOnDrop {
    gen: u64,
    done: mpsc::Sender<()>,
}

impl Drop for EndedOnDrop {
    fn drop(&mut self) {
        let _ = self.done.send(());
        crate::msgs::post_tray_host(self.gen, EV_ENDED);
    }
}

/// Starts the host's thread and returns at once: the thread makes the window and tells the UI ([`EV_READY`]), or ends and
/// tells it ([`EV_ENDED`]). `gen` names this host in those messages.
pub fn spawn(gen: u64, opts: Options) -> Result<HostHandle, String> {
    let (done_tx, done_rx) = mpsc::channel::<()>();
    let shared = Arc::new(Shared {
        hwnd: AtomicIsize::new(0),
        tid: AtomicU32::new(0),
        close: AtomicBool::new(false),
        counters: Counters::default(),
    });
    let for_thread = shared.clone();
    let thread = std::thread::Builder::new()
        .name("tray-host".into())
        .spawn(move || {
            let _ended = EndedOnDrop { gen, done: done_tx };
            let mut steps = Win32Steps::new(opts, for_thread, gen);
            if let Err(e) = run_steps(&mut steps) {
                log::warn!("tray host: {e}");
            }
        })
        .map_err(|e| format!("tray host thread: {e}"))?;
    Ok(HostHandle {
        shared,
        done: done_rx,
        thread: Some(thread),
    })
}

// --- the state of the window's thread ---------------------------------------------------------------------------------

/// A wait on a process that owns icons.
struct Watch {
    process: HANDLE,
    wait: HANDLE,
}

struct State {
    ours: isize,
    explorer: isize,
    cache: Cache,
    watches: HashMap<u32, Watch>,
    limiter: RaiseLimiter,
    gate: RebroadcastGate,
    parse_errors: u32,
    /// Calls are handed on to a window (explorer's, or `fixed_target`): not in an isolated host.
    forward: bool,
    /// Tests: forward to this window.
    fixed_target: Option<isize>,
    /// The real host (not isolated): it raises its window and broadcasts.
    real: bool,
    /// The processes the broadcast leaves out.
    skip: Vec<u32>,
    /// The system asked whether the session may end (`WM_QUERYENDSESSION`): a `WM_ENDSESSION` after it is the system's.
    ending: bool,
    start: Instant,
    reorder_hook: Option<HWINEVENTHOOK>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    /// The handle's shared part, for the counters (the hook's callback and the procedure have no other way to it).
    static SHARED: RefCell<Option<Arc<Shared>>> = const { RefCell::new(None) };
}

/// Runs `f` on the state unless it is borrowed already (a message sent to us while we forward).
fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

/// Counts one event on this thread's host.
fn bump(f: impl FnOnce(&Counters) -> &AtomicU32) {
    SHARED.with(|s| {
        if let Ok(g) = s.try_borrow() {
            if let Some(sh) = g.as_ref() {
                f(&sh.counters).fetch_add(1, Ordering::Relaxed);
            }
        }
    });
}

struct Win32Steps {
    class: Vec<u16>,
    hwnd: Option<HWND>,
    /// Processes the broadcast leaves out: this one and the guard. Kept here, not in the state: the last broadcast comes
    /// after `destroy` has cleared the state.
    skip: Vec<u32>,
    isolated: bool,
    forward_to: Option<isize>,
    shared: Arc<Shared>,
    gen: u64,
}

impl Win32Steps {
    fn new(opts: Options, shared: Arc<Shared>, gen: u64) -> Self {
        let mut skip = opts.skip_pids;
        skip.push(std::process::id());
        let isolated = opts.isolated_class.is_some();
        let class = wide(opts.isolated_class.as_deref().unwrap_or(CLASS));
        Self {
            class,
            hwnd: None,
            skip,
            isolated,
            forward_to: opts.forward_to,
            shared,
            gen,
        }
    }
}

impl Steps for Win32Steps {
    fn create(&mut self) -> Result<(), String> {
        RAISE_ARMED.store(false, Ordering::Release);
        TASKBAR_CREATED_MSG.store(taskbar_created(), Ordering::Release);
        // SAFETY: no arguments.
        let inst =
            unsafe { GetModuleHandleW(None) }.map_err(|e| format!("GetModuleHandle: {e}"))?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: inst.into(),
            lpszClassName: PCWSTR(self.class.as_ptr()),
            ..Default::default()
        };
        // SAFETY: `wc` and the class name outlive the call.
        if unsafe { RegisterClassExW(&wc) } == 0 {
            return Err(format!(
                "RegisterClassEx({CLASS}): {}",
                windows::core::Error::from_thread()
            ));
        }
        // An empty title and a hidden, unowned popup that is not in the shell process: the guard (`discover()`) and the
        // window model ignore it. 1 x 1 at 0,0: it is never shown.
        // SAFETY: the class is registered; every pointer outlives the call.
        let made = unsafe {
            CreateWindowExW(
                if self.isolated {
                    WS_EX_NOACTIVATE
                } else {
                    WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE
                },
                PCWSTR(self.class.as_ptr()),
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                self.isolated.then_some(HWND_MESSAGE),
                None,
                Some(inst.into()),
                None,
            )
        };
        let hwnd = match made {
            Ok(h) => h,
            Err(e) => {
                // SAFETY: the class was registered above by this module.
                let _ = unsafe { UnregisterClassW(PCWSTR(self.class.as_ptr()), Some(inst.into())) };
                return Err(format!("CreateWindowEx({CLASS}): {e}"));
            }
        };
        self.hwnd = Some(hwnd);
        HOST_HWND.store(raw(hwnd), Ordering::Release);
        SHARED.with(|s| *s.borrow_mut() = Some(self.shared.clone()));
        let explorer = if self.isolated {
            0
        } else {
            find_explorer_tray(raw(hwnd)).map_or(0, |(h, _)| h)
        };
        // One hook for the z-order of the desktop's windows, on this thread (it pumps messages): out of context, so the
        // callback runs here, between two messages. Our own process's windows are skipped.
        let hook = (!self.isolated)
            .then(|| {
                // SAFETY: a plain call; the callback is a plain function that only arms a timer.
                unsafe {
                    SetWinEventHook(
                        EVENT_OBJECT_REORDER,
                        EVENT_OBJECT_REORDER,
                        None,
                        Some(on_reorder),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    )
                }
            })
            .filter(|h| !h.is_invalid());
        if hook.is_none() && !self.isolated {
            log::warn!("tray host: no z-order hook; the window is raised after the broadcast only");
        }
        let state = State {
            ours: raw(hwnd),
            explorer,
            cache: Cache::default(),
            watches: HashMap::new(),
            limiter: RaiseLimiter::default(),
            gate: RebroadcastGate::default(),
            parse_errors: 0,
            forward: !self.isolated || self.forward_to.is_some(),
            fixed_target: self.forward_to,
            real: !self.isolated,
            skip: self.skip.clone(),
            ending: false,
            start: Instant::now(),
            reorder_hook: hook,
        };
        STATE.with(|s| *s.borrow_mut() = Some(state));
        log::info!(
            "tray host: window {:#x} (class {CLASS}), explorer's tray window {explorer:#x}",
            raw(hwnd)
        );
        // The message queue exists now (the window made it): a stop can be posted to the thread. A stop asked for before is
        // seen by `cancelled`.
        self.shared.hwnd.store(raw(hwnd), Ordering::SeqCst);
        // SAFETY: no arguments.
        let tid = unsafe { GetCurrentThreadId() };
        HOST_TID.store(tid, Ordering::SeqCst);
        self.shared.tid.store(tid, Ordering::SeqCst);
        Ok(())
    }

    fn cancelled(&self) -> bool {
        self.shared.close.load(Ordering::SeqCst)
    }

    fn ready(&mut self) {
        // The guard hears of the window from this thread, before the broadcast sends any app to it: if the UI dies right after,
        // the guard already knows it must tell the apps to go back. (The UI posts the same value when it hears `EV_READY`.)
        if !self.isolated {
            crate::guard::tray_hosting_from_host(true);
        }
        crate::msgs::post_tray_host(self.gen, EV_READY);
    }

    fn raise(&mut self) {
        let Some(h) = self.hwnd.filter(|_| !self.isolated) else {
            return;
        };
        raise_to_top(raw(h));
        for (id, ms) in [TIMER_RAISE_A, TIMER_RAISE_B]
            .into_iter()
            .zip(RAISE_AFTER_BROADCAST_MS)
        {
            // SAFETY: one-shot timers on our own window, killed when they fire.
            unsafe { SetTimer(Some(h), id, ms, None) };
        }
    }

    fn broadcast(&mut self) {
        if self.isolated {
            return;
        }
        let ok = broadcast_taskbar_created(&self.skip);
        log::info!(
            "tray host: TaskbarCreated broadcast {}",
            if ok { "posted" } else { "failed" }
        );
    }

    fn pump(&mut self) {
        let mut msg = MSG::default();
        // SAFETY: the standard message loop of the window's thread; `msg` outlives the calls. It ends on `WM_QUIT`, which
        // only this process's `HostHandle::close` (a thread message) or the window's own `WM_DESTROY` post.
        unsafe {
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    fn destroy(&mut self) {
        HOST_HWND.store(0, Ordering::Release);
        HOST_TID.store(0, Ordering::SeqCst);
        let state = STATE.with(|s| s.borrow_mut().take());
        if let Some(mut s) = state {
            if let Some(h) = s.reorder_hook.take() {
                // SAFETY: the hook came from `SetWinEventHook` on this thread.
                let _ = unsafe { UnhookWinEvent(h) };
            }
            for (_, w) in s.watches.drain() {
                end_watch(w, true);
            }
        }
        // SAFETY: the window belongs to this thread; destroying a window that is gone fails harmlessly.
        unsafe {
            if let Some(h) = self.hwnd.take() {
                if IsWindow(Some(h)).as_bool() {
                    let _ = DestroyWindow(h);
                }
            }
            if let Ok(inst) = GetModuleHandleW(None) {
                let _ = UnregisterClassW(PCWSTR(self.class.as_ptr()), Some(inst.into()));
            }
        }
        // The icons are gone with the window: apps put them back in explorer's tray.
        super::clear_model();
        SHARED.with(|s| *s.borrow_mut() = None);
        log::info!("tray host: window destroyed, class unregistered");
        log::debug!("tray host: counters {:?}", self.shared.counters);
    }
}

// --- explorer, z-order ----------------------------------------------------------------------------------------------

/// Explorer's own `Shell_TrayWnd` (`dbb_taskbar`'s lookup: the one owned by the process of the shell window; while there is
/// no shell window, explorer restarting, the first whose process image is explorer's), never `skip` (ours).
pub fn find_explorer_tray(skip: isize) -> Option<(isize, u32)> {
    explorer_tray_not(dbb_taskbar::os::windows::explorer_primary_taskbar(), skip)
        .map(|h| (h, pid_of(h)))
}

/// `found` unless it is `skip`: our own window must never be taken for explorer's (it would forward every call to itself).
fn explorer_tray_not(found: Option<isize>, skip: isize) -> Option<isize> {
    found.filter(|h| *h != skip)
}

/// What `FindWindow("Shell_TrayWnd")` returns now: the window an app that looks the taskbar up reaches first.
fn first_tray() -> isize {
    let class = wide(CLASS);
    // SAFETY: `class` is NUL-terminated and outlives the call.
    unsafe { FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) }
        .map(raw)
        .unwrap_or(0)
}

fn raise_to_top(ours: isize) -> bool {
    bump(|c| &c.raises);
    // SAFETY: our own window; no activation, no move, no resize.
    unsafe {
        SetWindowPos(
            hwnd_of(ours),
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    }
    .is_ok()
}

/// The z-order check: raises the window when an app would find another `Shell_TrayWnd` first. Rate-limited.
fn raise_if_needed() {
    let first = first_tray();
    let Some((ours, allowed)) = with_state(|s| {
        let now = s.start.elapsed().as_millis() as u64;
        (s.ours, s.limiter.allow(now))
    }) else {
        return;
    };
    if !needs_raise(first, ours) {
        return;
    }
    if !allowed {
        log::warn!("tray host: explorer's taskbar keeps getting above ours; not raising again for a moment");
        return;
    }
    log::debug!("tray host: {first:#x} was found before our window {ours:#x}: raising it");
    raise_to_top(ours);
}

const EVENT_OBJECT_REORDER: u32 = 0x8004;
const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;
const WINEVENT_SKIPOWNPROCESS: u32 = 0x0002;

/// The desktop announced a z-order change of its windows: one timer checks the order shortly after the first of a burst.
/// Every call is a wake-up of the thread: it is counted (`Counters::reorder_events`, `DBB_TRACE`'s `tray-reorder`).
unsafe extern "system" fn on_reorder(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    guarded("the z-order hook", (), || reorder_event(hwnd));
}

fn reorder_event(hwnd: HWND) {
    bump(|c| &c.reorder_events);
    crate::trace::count("tray-reorder", 0);
    // SAFETY: a plain call.
    if hwnd != unsafe { GetDesktopWindow() } {
        return;
    }
    bump(|c| &c.reorder_desktop);
    let ours = HOST_HWND.load(Ordering::Acquire);
    if ours != 0 && !RAISE_ARMED.swap(true, Ordering::AcqRel) {
        // SAFETY: a one-shot timer on our own window (this thread), killed when it fires.
        unsafe { SetTimer(Some(hwnd_of(ours)), TIMER_RAISE, RAISE_DEBOUNCE_MS, None) };
    }
}

// --- the broadcast --------------------------------------------------------------------------------------------------

fn taskbar_created() -> u32 {
    // SAFETY: the name is a NUL-terminated literal.
    unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }
}

/// Posts `TaskbarCreated` to every top-level window except those of the processes in `skip`: apps add their icons again to
/// whoever answers first. `true` when the message is registered and the enumeration ran.
pub fn broadcast_taskbar_created(skip: &[u32]) -> bool {
    let msg = taskbar_created();
    if msg == 0 {
        return false;
    }
    struct Args<'a> {
        msg: u32,
        skip: &'a [u32],
    }
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: `lp` is the address of the `Args` the caller keeps alive during the synchronous enumeration.
        let args = unsafe { &*(lp.0 as *const Args<'_>) };
        if broadcast_target(pid_of(raw(h)), args.skip) {
            // SAFETY: a post of a registered message to a top-level window; a window that went away fails harmlessly.
            let _ = unsafe { PostMessageW(Some(h), args.msg, WPARAM(0), LPARAM(0)) };
        }
        BOOL(1)
    }
    let args = Args { msg, skip };
    // SAFETY: `args` outlives the call, which is synchronous; the callback only reads it.
    unsafe { EnumWindows(Some(each), LPARAM(&args as *const Args<'_> as isize)) }.is_ok()
}

/// Explorer restarted (`TaskbarCreated` reached our window): its new taskbar may be above ours, so ours goes up at once;
/// explorer's window is looked up again; and one timer later the window is raised again and the other programs are told
/// once more (apps first re-added their icons to explorer's new taskbar).
fn on_taskbar_created(h: HWND) -> LRESULT {
    bump(|c| &c.restarts);
    let (real, allowed) = with_state(|s| {
        s.explorer = 0;
        (
            s.real,
            s.limiter.allow(s.start.elapsed().as_millis() as u64),
        )
    })
    .unwrap_or((false, false));
    if real {
        log::info!("tray host: explorer restarted (TaskbarCreated): raising the window, telling the apps again in {REBROADCAST_AFTER_RESTART_MS} ms");
        // Through the same limiter as every raise: a program that sends `TaskbarCreated` in a loop cannot make us raise in one.
        if allowed {
            raise_to_top(raw(h));
        } else {
            log::warn!("tray host: too many raises just now; the window is not raised for this TaskbarCreated");
        }
        // SAFETY: a one-shot timer on our own window; a second `TaskbarCreated` in the meantime moves it.
        unsafe { SetTimer(Some(h), TIMER_RESTART, REBROADCAST_AFTER_RESTART_MS, None) };
    }
    LRESULT(0)
}

/// The timer after a restart: raise again, tell the apps again (at most once per [`RebroadcastGate::MIN_GAP_MS`]).
fn on_restart_timer() {
    let Some((ours, raise, allowed, skip)) = with_state(|s| {
        let now = s.start.elapsed().as_millis() as u64;
        (
            s.ours,
            s.limiter.allow(now),
            s.gate.allow(now),
            s.skip.clone(),
        )
    }) else {
        return;
    };
    if raise {
        raise_to_top(ours);
    }
    if allowed {
        let ok = broadcast_taskbar_created(&skip);
        log::info!(
            "tray host: TaskbarCreated broadcast after the restart {}",
            if ok { "posted" } else { "failed" }
        );
    } else {
        log::warn!(
            "tray host: TaskbarCreated came again within {} ms; not telling the apps again",
            RebroadcastGate::MIN_GAP_MS
        );
    }
}

// --- the window procedure -------------------------------------------------------------------------------------------

#[cfg(test)]
static FORWARD_LOG: std::sync::Mutex<Vec<(u32, SendMode)>> = std::sync::Mutex::new(Vec::new());

/// Send `msg` to explorer's tray with a timeout and return its result. `None`: no explorer window, no answer, or too deep.
fn forward(msg: u32, wp: WPARAM, lp: LPARAM, payload: Payload) -> Option<LRESULT> {
    let target = with_state(|s| {
        if !s.forward {
            return 0;
        }
        if let Some(t) = s.fixed_target {
            return t;
        }
        // SAFETY: `IsWindow` accepts any handle value.
        if s.explorer == 0 || !unsafe { IsWindow(Some(hwnd_of(s.explorer))) }.as_bool() {
            s.explorer = find_explorer_tray(s.ours).map_or(0, |(h, _)| h);
        }
        s.explorer
    })
    .filter(|h| *h != 0)?;
    let target = hwnd_of(target);
    // A message that arrived by PostMessage cannot be answered; post it on. (`WM_COPYDATA` is always sent.)
    // SAFETY: no reserved argument.
    let sent = unsafe { InSendMessageEx(None) } != 0;
    if !sent && msg != policy::WM_COPYDATA {
        // SAFETY: posts a message to a window of the shell process.
        return unsafe { PostMessageW(Some(target), msg, wp, lp) }
            .is_ok()
            .then_some(LRESULT(0));
    }
    let depth = DepthGuard::depth();
    let mode = match forward_plan(depth, payload) {
        ForwardPlan::Send(m) => m,
        ForwardPlan::Answer => {
            bump(|c| &c.forwards_answered);
            log::warn!("tray host: {depth} forwards already wait for explorer; message {msg:#x} is answered here");
            return None;
        }
    };
    #[cfg(test)]
    FORWARD_LOG
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .push((depth, mode));
    bump(|c| {
        if depth == 0 {
            &c.forwards
        } else {
            &c.forwards_nested
        }
    });
    let _depth = DepthGuard::enter();
    let flags = if mode.block {
        SMTO_ABORTIFHUNG | SMTO_BLOCK
    } else {
        SMTO_ABORTIFHUNG
    };
    let mut result = 0usize;
    // SAFETY: for `WM_COPYDATA` `lp` is the `COPYDATASTRUCT` the system gave us, valid until we return; the system copies it
    // again for the target process. `result` outlives the call.
    let r = unsafe {
        SendMessageTimeoutW(
            target,
            msg,
            wp,
            lp,
            flags,
            mode.timeout_ms,
            Some(&mut result),
        )
    };
    (r.0 != 0).then_some(LRESULT(result as isize))
}

/// One `WM_COPYDATA`: copy the bytes out, understand them, keep the icon, hand the call on to explorer.
fn on_copydata(wp: WPARAM, lp: LPARAM) -> LRESULT {
    let cds = lp.0 as *const COPYDATASTRUCT;
    let mut handled = false;
    let mut kind = Payload::Other;
    if !cds.is_null() {
        // SAFETY: for `WM_COPYDATA` the system passes a valid `COPYDATASTRUCT` whose `lpData` addresses `cbData` readable bytes
        // for the duration of this call. The kind is read first; the size is capped before the slice is made, and only a tray
        // message is copied out.
        let (dw, bytes) = unsafe {
            let c = &*cds;
            let len = c.cbData as usize;
            if c.dwData != DW_DATA_TRAY
                || c.lpData.is_null()
                || len == 0
                || len > payload::MAX_PAYLOAD
            {
                (c.dwData, Vec::new())
            } else {
                (
                    c.dwData,
                    std::slice::from_raw_parts(c.lpData as *const u8, len).to_vec(),
                )
            }
        };
        kind = Payload::of_copydata(dw);
        if kind == Payload::Tray {
            match payload::parse(&bytes) {
                Ok(p) => handled = handle_packet(&p),
                Err(e) => note_parse_error(&e.to_string(), bytes.len()),
            }
        }
    }
    // Explorer gets the original call whatever we made of it: an unknown layout never breaks an app's icon.
    match forward(policy::WM_COPYDATA, wp, lp, kind) {
        Some(r) => r,
        // No explorer to ask (it is starting, or gone): the answer is ours.
        None => LRESULT(isize::from(handled)),
    }
}

fn note_parse_error(why: &str, len: usize) {
    with_state(|s| {
        s.parse_errors += 1;
        if s.parse_errors <= MAX_PARSE_LOGS {
            log::warn!(
                "tray host: payload not understood ({why}, {len} bytes); explorer still gets it"
            );
        }
    });
}

/// Keeps what a call means: the picture, the table, the wait on the app's process. `true` when the call was one we hold.
fn handle_packet(p: &Packet) -> bool {
    let n = &p.nid;
    let wants_icon =
        matches!(p.message, NIM_ADD | NIM_MODIFY) && n.flags & NIF_ICON != 0 && n.hicon != 0;
    let image = if wants_icon {
        match icons::extract(n.hicon) {
            Ok(img) => with_state(|s| s.cache.intern(img)),
            Err(e) => {
                log::debug!("tray host: icon {:#x} unreadable: {e}", n.hicon);
                None
            }
        }
    } else {
        None
    };
    let pid = pid_of(n.hwnd);
    let applied = super::apply(p, image, pid);
    if applied.changed {
        crate::msgs::post_tray();
    }
    use dbb_win::tray::table::Outcome;
    if let Some(idle) = applied.idle_pid {
        unwatch_process(idle);
    }
    if pid != 0 && matches!(applied.outcome, Outcome::Added | Outcome::Modified) {
        watch_process(pid);
    }
    matches!(
        applied.outcome,
        Outcome::Added
            | Outcome::Modified
            | Outcome::Deleted
            | Outcome::Focus
            | Outcome::VersionSet(_)
    )
}

// --- apps that end -------------------------------------------------------------------------------------------------------

/// Waits on `pid` (once): when it ends, `WM_APP_PROCESS_EXIT` comes to our window and its icons go. A process that cannot
/// be opened (an elevated app) is not waited on; its icons go when their window does (`IsWindow`, on the UI's next read).
fn watch_process(pid: u32) {
    let ours = HOST_HWND.load(Ordering::Acquire);
    if ours == 0
        || with_state(|s| s.watches.contains_key(&pid) || s.watches.len() >= MAX_WATCHES)
            != Some(false)
    {
        return;
    }
    // SAFETY: a plain call; the handle is closed in `end_watch`.
    let Ok(process) = (unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }) else {
        return;
    };
    let mut wait = HANDLE::default();
    // SAFETY: the callback is a plain function that only posts a message; the context is the pid by value.
    let registered = unsafe {
        RegisterWaitForSingleObject(
            &mut wait,
            process,
            Some(on_process_exit),
            Some(pid as usize as *const c_void),
            u32::MAX,
            WORKER_THREAD_FLAGS(0x0000_0008),
        )
    };
    match registered {
        Ok(()) => {
            with_state(|s| s.watches.insert(pid, Watch { process, wait }));
        }
        Err(e) => {
            log::debug!("tray host: no wait on process {pid}: {e}");
            // SAFETY: opened above and not used again.
            let _ = unsafe { CloseHandle(process) };
        }
    }
}

/// The model has no icon of `pid` any more: its wait is not needed.
fn unwatch_process(pid: u32) {
    if let Some(w) = with_state(|s| s.watches.remove(&pid)).flatten() {
        end_watch(w, false);
    }
}

/// Runs on a thread-pool thread when a watched process ended.
unsafe extern "system" fn on_process_exit(ctx: *mut c_void, _timed_out: bool) {
    let pid = ctx as usize;
    guarded("a process wait", (), || {
        let ours = HOST_HWND.load(Ordering::Acquire);
        if ours != 0 {
            // SAFETY: a plain post; a window that is gone fails harmlessly.
            let _ = unsafe {
                PostMessageW(
                    Some(hwnd_of(ours)),
                    WM_APP_PROCESS_EXIT,
                    WPARAM(pid),
                    LPARAM(0),
                )
            };
        }
    });
}

/// Releases a wait and the process handle. `blocking`: wait for a callback that may be running (the host ends).
fn end_watch(w: Watch, blocking: bool) {
    // SAFETY: the handles came from `RegisterWaitForSingleObject` and `OpenProcess` and are released once.
    unsafe {
        let _ = UnregisterWaitEx(
            w.wait,
            if blocking {
                Some(INVALID_HANDLE_VALUE)
            } else {
                None
            },
        );
        let _ = CloseHandle(w.process);
    }
}

/// `WM_APP_PROCESS_EXIT` for `pid`: believed only when we wait on that process and its handle is signalled. Any process can
/// post the message; none can end another's icons with it.
fn on_process_ended(pid: u32) {
    let real = with_state(|s| {
        s.watches
            .get(&pid)
            .is_some_and(|w| process_has_ended(w.process))
    })
    .unwrap_or(false);
    if !real {
        bump(|c| &c.false_process_exit);
        log::debug!("tray host: a message said process {pid} ended; it is not one we wait on, or it still runs");
        return;
    }
    if let Some(w) = with_state(|s| s.watches.remove(&pid)).flatten() {
        end_watch(w, false);
    }
    if super::remove_pid(pid) {
        crate::msgs::post_tray();
    }
}

// --- the procedure ---------------------------------------------------------------------------------------------------------

/// Forward a message other than `WM_COPYDATA` when the policy says it is addressed to the taskbar.
fn on_other(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if !policy::should_forward(msg) {
        // SAFETY: default handling of a message of our own window.
        return unsafe { DefWindowProcW(h, msg, wp, lp) };
    }
    forward(msg, wp, lp, Payload::Other).unwrap_or(LRESULT(0))
}

/// Tests: a message that makes the procedure panic (the host must end cleanly, not abort the process).
#[cfg(test)]
const WM_APP_TEST_PANIC: u32 = WM_APP + 99;

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // A panic must not unwind out of a window procedure. The message gets 0 and the host ends (`guarded`).
    guarded("the window procedure", LRESULT(0), || {
        handle_message(h, msg, wp, lp)
    })
}

fn handle_message(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        #[cfg(test)]
        WM_APP_TEST_PANIC => panic!("a test panic in the window procedure"),
        policy::WM_COPYDATA => on_copydata(wp, lp),
        WM_APP_PROCESS_EXIT => {
            on_process_ended(wp.0 as u32);
            LRESULT(0)
        }
        WM_TIMER => {
            // SAFETY: the timers were created for this window.
            unsafe { KillTimer(Some(h), wp.0).ok() };
            match wp.0 {
                TIMER_RAISE => {
                    RAISE_ARMED.store(false, Ordering::Release);
                    raise_if_needed();
                }
                TIMER_RAISE_A | TIMER_RAISE_B => raise_if_needed(),
                TIMER_RESTART => on_restart_timer(),
                _ => {}
            }
            LRESULT(0)
        }
        // A close sent to "the taskbar" by another program (an Exit-Explorer helper, a window closer) is for explorer's taskbar,
        // not for us: a host that obeyed it would be gone while the setting is on. Only our own stop ends the loop.
        WM_CLOSE => {
            bump(|c| &c.foreign_close);
            forward(msg, wp, lp, Payload::Other).unwrap_or(LRESULT(0))
        }
        WM_DESTROY => {
            // SAFETY: ends the message loop of this thread.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_QUERYENDSESSION => {
            with_state(|s| s.ending = true);
            LRESULT(1)
        }
        WM_ENDSESSION => {
            // The system asks first (`WM_QUERYENDSESSION`); a bare `WM_ENDSESSION` from another program is not the session ending,
            // and a cancelled end (`wParam` 0) takes the question back.
            if with_state(|s| end_session(&mut s.ending, wp.0 != 0)) == Some(true) {
                // SAFETY: closes our own window on its own thread.
                unsafe { DestroyWindow(h).ok() };
            }
            LRESULT(0)
        }
        m if m != 0 && m == TASKBAR_CREATED_MSG.load(Ordering::Acquire) => on_taskbar_created(h),
        _ => on_other(h, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::sync::{Mutex, MutexGuard};

    /// The host's window, model and a few statics belong to the one host a process runs: the tests that make a window run one
    /// at a time.
    static ONE_HOST: Mutex<()> = Mutex::new(());

    fn one_host() -> MutexGuard<'static, ()> {
        ONE_HOST.lock().unwrap_or_else(|p| p.into_inner())
    }

    #[derive(Default)]
    struct Fake {
        log: Vec<&'static str>,
        fail_create: bool,
        panic_in_pump: bool,
        cancelled: bool,
    }

    impl Steps for Fake {
        fn create(&mut self) -> Result<(), String> {
            self.log.push("create");
            if self.fail_create {
                Err("no window".into())
            } else {
                Ok(())
            }
        }
        fn cancelled(&self) -> bool {
            self.cancelled
        }
        fn ready(&mut self) {
            self.log.push("ready");
        }
        fn raise(&mut self) {
            self.log.push("raise");
        }
        fn broadcast(&mut self) {
            self.log.push("broadcast");
        }
        fn pump(&mut self) {
            self.log.push("pump");
            if self.panic_in_pump {
                panic!("the host thread panicked");
            }
        }
        fn destroy(&mut self) {
            self.log.push("destroy");
        }
    }

    #[test]
    fn a_host_creates_announces_raises_and_tells_the_apps_then_undoes_it_in_that_order() {
        let mut f = Fake::default();
        run_steps(&mut f).unwrap();
        // The UI and the guard know the window before the apps are told, and it is gone before they are told again.
        assert_eq!(
            f.log,
            [
                "create",
                "ready",
                "raise",
                "broadcast",
                "pump",
                "destroy",
                "broadcast"
            ]
        );
    }

    #[test]
    fn a_host_that_could_not_make_its_window_broadcasts_nothing() {
        let mut f = Fake {
            fail_create: true,
            ..Fake::default()
        };
        assert_eq!(run_steps(&mut f), Err("no window".into()));
        assert_eq!(
            f.log,
            ["create"],
            "nothing was changed, so nothing is undone"
        );
    }

    #[test]
    fn a_stop_asked_for_before_the_window_was_announced_destroys_it_and_tells_nobody() {
        let mut f = Fake {
            cancelled: true,
            ..Fake::default()
        };
        run_steps(&mut f).unwrap();
        assert_eq!(
            f.log,
            ["create", "destroy"],
            "the apps never heard of this host: nothing to take back"
        );
    }

    #[test]
    fn a_panic_in_the_loop_still_destroys_the_window_and_tells_the_apps_to_go_back_to_explorer() {
        let mut f = Fake {
            panic_in_pump: true,
            ..Fake::default()
        };
        let r = catch_unwind(AssertUnwindSafe(|| {
            let _ = run_steps(&mut f);
        }));
        assert!(r.is_err());
        assert_eq!(
            f.log,
            [
                "create",
                "ready",
                "raise",
                "broadcast",
                "pump",
                "destroy",
                "broadcast"
            ]
        );
    }

    #[test]
    fn the_window_is_raised_only_when_another_tray_window_comes_first() {
        assert!(!needs_raise(0x10, 0x10), "ours is first");
        assert!(needs_raise(0x20, 0x10), "explorer's is above");
        assert!(
            !needs_raise(0, 0x10),
            "no tray window found at all: nothing to fix"
        );
    }

    #[test]
    fn a_fight_over_the_z_order_is_limited_and_a_quiet_period_allows_raising_again() {
        let mut l = RaiseLimiter::default();
        for i in 0..RaiseLimiter::MAX as u64 {
            assert!(l.allow(i), "{i}");
        }
        assert!(!l.allow(100), "too many in the window");
        assert!(!l.allow(RaiseLimiter::WINDOW_MS - 1));
        // The first raise left the window at 0 + 2000.
        assert!(l.allow(RaiseLimiter::WINDOW_MS), "the oldest ones aged out");
        let mut spaced = RaiseLimiter::default();
        for k in 0..100u64 {
            assert!(
                spaced.allow(k * 500),
                "a raise every half second is never limited"
            );
        }
    }

    #[test]
    fn after_an_explorer_restart_the_apps_are_told_again_at_most_once_in_a_while() {
        let mut g = RebroadcastGate::default();
        assert!(g.allow(0), "the first restart is answered");
        assert!(!g.allow(1), "a second one right after is not");
        assert!(!g.allow(RebroadcastGate::MIN_GAP_MS - 1));
        assert!(g.allow(RebroadcastGate::MIN_GAP_MS), "a later restart is");
        assert!(
            !g.allow(RebroadcastGate::MIN_GAP_MS + 10),
            "the gap counts from the last broadcast, not the first"
        );
        // A program that answers every TaskbarCreated with its own cannot keep us broadcasting: a flood is one broadcast.
        let mut flood = RebroadcastGate::default();
        let made = (0..1000u64).filter(|t| flood.allow(*t)).count();
        assert_eq!(made, 1);
    }

    #[test]
    fn a_tray_forward_inside_a_wait_blocks_and_is_shorter_an_app_bar_one_keeps_the_full_time_and_a_deep_one_is_answered_here(
    ) {
        for p in [Payload::Tray, Payload::Other] {
            assert_eq!(
                forward_plan(0, p),
                ForwardPlan::Send(SendMode {
                    block: false,
                    timeout_ms: FORWARD_TIMEOUT_MS
                }),
                "{p:?}"
            );
            for depth in [MAX_FORWARD_DEPTH, 3, 100, u32::MAX] {
                assert_eq!(forward_plan(depth, p), ForwardPlan::Answer, "{p:?} {depth}");
            }
        }
        let tray = ForwardPlan::Send(SendMode {
            block: true,
            timeout_ms: NESTED_TIMEOUT_MS,
        });
        assert_eq!(
            forward_plan(1, Payload::Tray),
            tray,
            "from inside the first wait: nothing else is dispatched, and not for long"
        );
        // ABM_NEW / QUERYPOS / SETPOS / GETTASKBARPOS (`dwData` != 1) are not repeated by anyone: no early timeout.
        let bar = ForwardPlan::Send(SendMode {
            block: true,
            timeout_ms: FORWARD_TIMEOUT_MS,
        });
        assert_eq!(forward_plan(1, Payload::Other), bar);
        // (`NESTED_TIMEOUT_MS < FORWARD_TIMEOUT_MS` and `STOP_WAIT` above every wait in a chain are compile-time asserts.)
    }

    #[test]
    fn only_a_shell_notify_icon_call_is_a_tray_payload() {
        assert_eq!(Payload::of_copydata(DW_DATA_TRAY), Payload::Tray);
        for dw in [0, 2, 3, usize::MAX] {
            assert_eq!(Payload::of_copydata(dw), Payload::Other, "{dw}");
        }
    }

    #[test]
    fn the_depth_counts_the_forwards_in_progress_and_gives_them_back() {
        assert_eq!(DepthGuard::depth(), 0);
        let a = DepthGuard::enter();
        assert_eq!(DepthGuard::depth(), 1);
        {
            let _b = DepthGuard::enter();
            assert_eq!(DepthGuard::depth(), 2);
        }
        assert_eq!(DepthGuard::depth(), 1);
        drop(a);
        assert_eq!(DepthGuard::depth(), 0);
        // A panic that unwinds through a forward does not leave the thread deeper than it was.
        let _ = catch_unwind(|| {
            let _g = DepthGuard::enter();
            panic!("inside a forward");
        });
        assert_eq!(DepthGuard::depth(), 0);
    }

    #[test]
    fn a_process_is_alive_until_it_ends_and_a_signalled_handle_is_an_ended_one() {
        use std::os::windows::io::AsRawHandle;
        assert!(process_alive(std::process::id()));
        let mut child = std::process::Command::new("cmd")
            .args(["/c", "ping -n 30 127.0.0.1 > nul"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("cmd");
        let pid = child.id();
        let handle = HANDLE(child.as_raw_handle());
        assert!(process_alive(pid) && !process_has_ended(handle), "it runs");
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(process_has_ended(handle), "its handle is signalled");
        assert!(
            !process_alive(pid),
            "and nobody can open it any more, or it is signalled"
        );
    }

    /// A message-only window of its own class on its own thread that stands in for explorer's taskbar: it records the
    /// messages it gets and, for the first `WM_COPYDATA`, sends one back to the host while the host waits for it (what
    /// explorer does when it talks to us in the middle of a call).
    mod fake_explorer {
        use super::*;
        use std::sync::atomic::AtomicUsize;
        use windows::Win32::UI::WindowsAndMessaging::SendMessageW;

        pub static HOST: AtomicIsize = AtomicIsize::new(0);
        pub static COPYDATA: AtomicUsize = AtomicUsize::new(0);
        pub static CLOSES: AtomicUsize = AtomicUsize::new(0);
        pub static RE_ENTER: AtomicBool = AtomicBool::new(false);

        pub const ANSWER: isize = 42;
        pub const NESTED_ANSWER: isize = 7;

        unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
            match msg {
                policy::WM_COPYDATA => {
                    let n = COPYDATA.fetch_add(1, Ordering::SeqCst);
                    if n == 0 && RE_ENTER.load(Ordering::SeqCst) {
                        // Explorer sends to the host while the host's call waits for this very answer.
                        let bytes = [0u8; 8];
                        let cds = COPYDATASTRUCT {
                            dwData: 0,
                            cbData: bytes.len() as u32,
                            lpData: bytes.as_ptr() as *mut c_void,
                        };
                        // SAFETY: `cds` and `bytes` outlive the call.
                        let r = unsafe {
                            SendMessageW(
                                hwnd_of(HOST.load(Ordering::SeqCst)),
                                policy::WM_COPYDATA,
                                Some(WPARAM(0)),
                                Some(LPARAM(&cds as *const _ as isize)),
                            )
                        };
                        assert_eq!(
                            r.0, NESTED_ANSWER,
                            "the nested call got the nested answer of this window"
                        );
                        LRESULT(ANSWER)
                    } else if n == 0 {
                        LRESULT(ANSWER)
                    } else {
                        LRESULT(NESTED_ANSWER)
                    }
                }
                WM_CLOSE => {
                    CLOSES.fetch_add(1, Ordering::SeqCst);
                    LRESULT(0)
                }
                // SAFETY: default handling of a message of this window.
                _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
            }
        }

        /// The window on a thread of its own; `stop` ends the thread.
        pub struct Fake {
            pub hwnd: isize,
            thread: Option<std::thread::JoinHandle<()>>,
            tid: u32,
        }

        pub fn start(class: &str) -> Fake {
            COPYDATA.store(0, Ordering::SeqCst);
            CLOSES.store(0, Ordering::SeqCst);
            let class = wide(class);
            let (tx, rx) = mpsc::channel::<(isize, u32)>();
            let thread = std::thread::spawn(move || {
                // SAFETY: a registered class and a window of this thread; the loop is the standard one.
                unsafe {
                    let inst = GetModuleHandleW(None).unwrap();
                    let wc = WNDCLASSEXW {
                        cbSize: size_of::<WNDCLASSEXW>() as u32,
                        lpfnWndProc: Some(proc),
                        hInstance: inst.into(),
                        lpszClassName: PCWSTR(class.as_ptr()),
                        ..Default::default()
                    };
                    assert_ne!(RegisterClassExW(&wc), 0);
                    let h = CreateWindowExW(
                        WS_EX_NOACTIVATE,
                        PCWSTR(class.as_ptr()),
                        w!(""),
                        WS_POPUP,
                        0,
                        0,
                        1,
                        1,
                        Some(HWND_MESSAGE),
                        None,
                        Some(inst.into()),
                        None,
                    )
                    .unwrap();
                    tx.send((raw(h), GetCurrentThreadId())).unwrap();
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                        DispatchMessageW(&msg);
                    }
                    let _ = DestroyWindow(h);
                    let _ = UnregisterClassW(PCWSTR(class.as_ptr()), Some(inst.into()));
                }
            });
            let (hwnd, tid) = rx
                .recv_timeout(Duration::from_secs(5))
                .expect("the fake explorer's window");
            Fake {
                hwnd,
                thread: Some(thread),
                tid,
            }
        }

        impl Drop for Fake {
            fn drop(&mut self) {
                // SAFETY: a plain post to the thread of the window.
                let _ = unsafe { PostThreadMessageW(self.tid, WM_QUIT, WPARAM(0), LPARAM(0)) };
                if let Some(t) = self.thread.take() {
                    let _ = t.join();
                }
            }
        }
    }

    /// Waits for the window of `host` (the thread makes it after `spawn` returned).
    fn window_of(host: &HostHandle) -> HWND {
        let until = Instant::now() + Duration::from_secs(5);
        while host.hwnd() == 0 {
            assert!(Instant::now() < until, "the host made no window");
            std::thread::sleep(Duration::from_millis(2));
        }
        hwnd_of(host.hwnd())
    }

    fn isolated(tag: &str) -> Options {
        Options {
            isolated_class: Some(format!("dbb_tray_host_test_{tag}_{}", std::process::id())),
            ..Options::default()
        }
    }

    fn send_copydata(to: HWND, dw: usize, bytes: &[u8]) -> isize {
        use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
        let cds = COPYDATASTRUCT {
            dwData: dw,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as *mut c_void,
        };
        // SAFETY: `cds` and `bytes` outlive the call; `SendMessage` returns after the window procedure has run.
        unsafe {
            SendMessageW(
                to,
                policy::WM_COPYDATA,
                Some(WPARAM(0x1234)),
                Some(LPARAM(&cds as *const _ as isize)),
            )
        }
        .0
    }

    /// The real window code on a message-only window of a private class: another thread sends synthetic `Shell_NotifyIcon`
    /// calls, the model follows, the stop leaves nothing. Explorer is never asked and nobody is told (`isolated_class`).
    #[test]
    fn an_isolated_host_window_takes_calls_from_another_thread_into_the_model_and_ends_cleanly() {
        use dbb_win::tray::payload::synth::{build, Spec};
        use dbb_win::tray::payload::{NIF_MESSAGE, NIF_STATE, NIF_TIP, NIM_DELETE, NIM_SETVERSION};
        use dbb_win::tray::table::NIS_HIDDEN;
        use windows::Win32::UI::WindowsAndMessaging::{LoadIconW, IDI_APPLICATION};

        let _one = one_host();
        let mut host = spawn(1, isolated("model")).expect("a thread");
        let ours = window_of(&host);
        // SAFETY: a plain query of a window we made.
        assert!(unsafe { IsWindow(Some(ours)) }.as_bool());
        let send = |dw: usize, bytes: &[u8]| send_copydata(ours, dw, bytes);
        // SAFETY: a stock icon handle needs no cleanup.
        let icon = unsafe { LoadIconW(None, IDI_APPLICATION) }
            .expect("a stock icon")
            .0 as isize;
        // The call names our own window, so its process is this one (it is waited on and ends with the test).
        let base = Spec {
            hwnd: raw(ours),
            uid: 1,
            hicon: icon,
            tip: "isolated".to_owned(),
            ..Spec::default()
        };

        assert_eq!(crate::tray::visible_count(), 0);
        assert_eq!(
            send(DW_DATA_TRAY, &build(&base)),
            1,
            "an add is held (explorer is not asked, the answer is ours)"
        );
        let icons = crate::tray::snapshot();
        assert_eq!(icons.len(), 1);
        assert_eq!(
            (icons[0].uid, icons[0].tip.as_str(), icons[0].version),
            (1, "isolated", 0)
        );
        assert!(
            icons[0]
                .image
                .as_ref()
                .is_some_and(|i| i.w > 0 && i.rgba.len() as u32 == i.w * i.h * 4),
            "the picture was read while the call waited"
        );
        assert_eq!(icons[0].pid, std::process::id());

        assert_eq!(
            send(
                DW_DATA_TRAY,
                &build(&Spec {
                    message: NIM_SETVERSION,
                    version_or_timeout: 4,
                    ..base.clone()
                })
            ),
            1
        );
        assert_eq!(crate::tray::snapshot()[0].version, 4);
        let tip = Spec {
            message: dbb_win::tray::payload::NIM_MODIFY,
            flags: NIF_TIP,
            tip: "new tip".to_owned(),
            ..base.clone()
        };
        assert_eq!(send(DW_DATA_TRAY, &build(&tip)), 1);
        assert_eq!(crate::tray::snapshot()[0].tip, "new tip");
        let hide = Spec {
            message: dbb_win::tray::payload::NIM_MODIFY,
            flags: NIF_STATE | NIF_MESSAGE,
            state: NIS_HIDDEN,
            state_mask: NIS_HIDDEN,
            ..base.clone()
        };
        assert_eq!(send(DW_DATA_TRAY, &build(&hide)), 1);
        assert_eq!(
            crate::tray::visible_count(),
            0,
            "hidden by the app: kept, not listed"
        );

        // Calls that are not understood change nothing and are answered FALSE; none of them stops the window.
        let mut bad = build(&base);
        bad.truncate(100);
        assert_eq!(send(DW_DATA_TRAY, &bad), 0, "truncated");
        assert_eq!(send(DW_DATA_TRAY, &[]), 0, "empty");
        assert_eq!(
            send(0, &[1, 2, 3, 4, 5, 6, 7, 8]),
            0,
            "an app bar message is not ours to hold"
        );
        assert_eq!(
            send(
                DW_DATA_TRAY,
                &build(&Spec {
                    message: NIM_DELETE,
                    uid: 99,
                    ..base.clone()
                })
            ),
            0,
            "an icon we do not know"
        );

        assert_eq!(
            send(
                DW_DATA_TRAY,
                &build(&Spec {
                    message: NIM_DELETE,
                    ..base.clone()
                })
            ),
            1
        );
        assert_eq!(crate::tray::snapshot().len(), 0);
        assert_eq!(send(DW_DATA_TRAY, &build(&base)), 1);
        assert_eq!(crate::tray::visible_count(), 1);

        // The stop: the window is gone, the class is free again, the model is empty.
        host.close();
        assert!(host.wait(Duration::from_secs(5)), "the thread ended");
        // SAFETY: a plain query.
        assert!(!unsafe { IsWindow(Some(ours)) }.as_bool());
        assert_eq!(
            crate::tray::visible_count(),
            0,
            "the icons go with the window"
        );
        let mut again = spawn(2, isolated("model")).expect("a thread");
        window_of(&again);
        again.close();
        assert!(
            again.wait(Duration::from_secs(5)),
            "the class was unregistered: a second host could be made"
        );
    }

    #[test]
    fn a_stop_asked_for_while_the_thread_is_starting_ends_it_and_leaves_no_orphan_window() {
        let _one = one_host();
        for round in 0..30 {
            let mut host = spawn(round, isolated("early")).expect("a thread");
            host.close();
            assert!(
                host.wait(Duration::from_secs(5)),
                "round {round}: the thread ended"
            );
            assert_ne!(host.hwnd(), 0, "the window existed once");
            // SAFETY: a plain query.
            assert!(
                !unsafe { IsWindow(Some(hwnd_of(host.hwnd()))) }.as_bool(),
                "round {round}: no window is left"
            );
        }
    }

    #[test]
    fn forwarding_inside_a_forward_is_bounded_and_a_foreign_close_or_end_of_session_does_not_stop_the_host(
    ) {
        use dbb_win::tray::payload::synth::{build, Spec};
        use windows::Win32::UI::WindowsAndMessaging::{LoadIconW, SendMessageW, IDI_APPLICATION};

        let _one = one_host();
        let fake = fake_explorer::start(&format!("dbb_fake_explorer_{}", std::process::id()));
        FORWARD_LOG
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        let mut host = spawn(
            3,
            Options {
                forward_to: Some(fake.hwnd),
                ..isolated("forward")
            },
        )
        .expect("a thread");
        let ours = window_of(&host);
        fake_explorer::HOST.store(raw(ours), Ordering::SeqCst);

        // 1. A call is forwarded and explorer's own answer comes back. While the host waits, "explorer" sends to the host:
        // that call is forwarded from inside the wait, blocks, and cannot nest again.
        fake_explorer::RE_ENTER.store(true, Ordering::SeqCst);
        assert_eq!(send_copydata(ours, 0, &[0u8; 8]), fake_explorer::ANSWER);
        let log = FORWARD_LOG
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        assert_eq!(
            log,
            [(0, SendMode { block: false, timeout_ms: FORWARD_TIMEOUT_MS }), (1, SendMode { block: true, timeout_ms: FORWARD_TIMEOUT_MS })],
            "one wait that dispatches, one nested wait that does not (an app bar payload: still the full time)"
        );
        assert_eq!(fake_explorer::COPYDATA.load(Ordering::SeqCst), 2);
        let c = host.counters();
        assert_eq!(
            (
                c.forwards.load(Ordering::Relaxed),
                c.forwards_nested.load(Ordering::Relaxed),
                c.forwards_answered.load(Ordering::Relaxed)
            ),
            (1, 1, 0)
        );
        assert_eq!(DepthGuard::depth(), 0, "the test thread forwards nothing");

        // 2. A tray message the host holds is still answered by explorer, once the nesting is over.
        fake_explorer::RE_ENTER.store(false, Ordering::SeqCst);
        // SAFETY: a stock icon handle needs no cleanup.
        let icon = unsafe { LoadIconW(None, IDI_APPLICATION) }
            .expect("a stock icon")
            .0 as isize;
        let add = Spec {
            hwnd: raw(ours),
            uid: 3,
            hicon: icon,
            ..Spec::default()
        };
        assert_eq!(
            send_copydata(ours, DW_DATA_TRAY, &build(&add)),
            fake_explorer::NESTED_ANSWER,
            "explorer's answer is the app's answer"
        );
        assert_eq!(
            crate::tray::snapshot().len(),
            1,
            "and the icon is held anyway"
        );

        // 3. A WM_CLOSE from another program goes to explorer; the host stays.
        // SAFETY: a plain send to a window of another thread.
        unsafe { SendMessageW(ours, WM_CLOSE, Some(WPARAM(0)), Some(LPARAM(0))) };
        assert_eq!(
            fake_explorer::CLOSES.load(Ordering::SeqCst),
            1,
            "explorer got the close"
        );
        // SAFETY: a plain query.
        assert!(
            unsafe { IsWindow(Some(ours)) }.as_bool(),
            "the host did not obey it"
        );
        assert_eq!(host.counters().foreign_close.load(Ordering::Relaxed), 1);
        assert_eq!(crate::tray::snapshot().len(), 1);

        // 4. A bare WM_ENDSESSION is not the session ending; one after WM_QUERYENDSESSION is, and then the thread ends. A
        // cancelled end (wParam 0) takes the question back.
        // SAFETY: plain sends to a window of another thread.
        unsafe {
            SendMessageW(ours, WM_ENDSESSION, Some(WPARAM(1)), Some(LPARAM(0)));
            assert!(
                IsWindow(Some(ours)).as_bool(),
                "no WM_QUERYENDSESSION came before"
            );
            assert_eq!(
                SendMessageW(ours, WM_QUERYENDSESSION, Some(WPARAM(0)), Some(LPARAM(0))).0,
                1
            );
            SendMessageW(ours, WM_ENDSESSION, Some(WPARAM(0)), Some(LPARAM(0)));
            SendMessageW(ours, WM_ENDSESSION, Some(WPARAM(1)), Some(LPARAM(0)));
            assert!(
                IsWindow(Some(ours)).as_bool(),
                "the end was cancelled: a later bare WM_ENDSESSION is not the system's"
            );
        }

        // 5. A message that says a process ended is believed only for a process that did: this one lives on.
        // SAFETY: a plain send to a window of another thread.
        unsafe {
            SendMessageW(
                ours,
                WM_APP_PROCESS_EXIT,
                Some(WPARAM(std::process::id() as usize)),
                Some(LPARAM(0)),
            )
        };
        assert_eq!(
            host.counters().false_process_exit.load(Ordering::Relaxed),
            1
        );
        assert_eq!(
            crate::tray::snapshot().len(),
            1,
            "the icon of a live process stays"
        );
        // The same for a pid the host never waited on.
        // SAFETY: as above.
        unsafe { SendMessageW(ours, WM_APP_PROCESS_EXIT, Some(WPARAM(1)), Some(LPARAM(0))) };
        assert_eq!(
            host.counters().false_process_exit.load(Ordering::Relaxed),
            2
        );

        // 6. TaskbarCreated (explorer restarted): the host notices (and, being isolated, does nothing else).
        let tc = taskbar_created();
        // SAFETY: a plain send of a registered message.
        unsafe { SendMessageW(ours, tc, Some(WPARAM(0)), Some(LPARAM(0))) };
        assert_eq!(host.counters().restarts.load(Ordering::Relaxed), 1);
        assert!(unsafe { IsWindow(Some(ours)) }.as_bool());

        // 7. The system's session end does end it: query first, then end.
        // SAFETY: plain sends to a window of another thread.
        unsafe {
            assert_eq!(
                SendMessageW(ours, WM_QUERYENDSESSION, Some(WPARAM(0)), Some(LPARAM(0))).0,
                1
            );
            SendMessageW(ours, WM_ENDSESSION, Some(WPARAM(1)), Some(LPARAM(0)));
        }
        assert!(
            host.wait(Duration::from_secs(5)),
            "the thread ended with the session"
        );
        // SAFETY: a plain query.
        assert!(!unsafe { IsWindow(Some(ours)) }.as_bool());
        assert_eq!(crate::tray::visible_count(), 0);
    }

    #[test]
    fn explorers_window_is_never_ours() {
        assert_eq!(explorer_tray_not(Some(0x20), 0x10), Some(0x20));
        assert_eq!(
            explorer_tray_not(Some(0x10), 0x10),
            None,
            "our own window is not the one to forward to"
        );
        assert_eq!(
            explorer_tray_not(None, 0x10),
            None,
            "explorer is restarting: nothing to forward to yet"
        );
    }

    #[test]
    fn a_session_ends_the_host_only_after_the_systems_question_and_a_cancelled_end_takes_the_question_back(
    ) {
        let mut asked = false;
        assert!(
            !end_session(&mut asked, true),
            "a bare WM_ENDSESSION(1) from another program"
        );
        asked = true;
        assert!(
            !end_session(&mut asked, false),
            "the session end was cancelled"
        );
        assert!(!asked, "...and so was the question");
        assert!(
            !end_session(&mut asked, true),
            "a later bare WM_ENDSESSION(1) is still nobody's end of session"
        );
        asked = true;
        assert!(end_session(&mut asked, true), "asked, then ended");
        assert!(!asked);
    }

    #[test]
    fn a_panic_in_a_callback_is_caught_answered_and_does_not_unwind_into_the_system() {
        assert_eq!(guarded("test", 7, || 3), 3);
        // (no host runs here: `HOST_TID` is 0 or another test's, which is not touched while this runs)
        let _one = one_host();
        assert_eq!(
            guarded("test", 7, || -> i32 { panic!("inside a callback") }),
            7
        );
    }

    #[test]
    fn a_panic_in_the_window_procedure_ends_the_host_cleanly_and_the_class_is_free_again() {
        use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
        let _one = one_host();
        let mut host = spawn(7, isolated("panic")).expect("a thread");
        let ours = window_of(&host);
        // SAFETY: a plain send to a window of another thread; the procedure answers 0 for the panic.
        let r = unsafe { SendMessageW(ours, WM_APP_TEST_PANIC, Some(WPARAM(0)), Some(LPARAM(0))) };
        assert_eq!(r.0, 0);
        assert!(
            host.wait(Duration::from_secs(5)),
            "the thread ended on its own: the loop got a WM_QUIT"
        );
        // SAFETY: a plain query.
        assert!(
            !unsafe { IsWindow(Some(ours)) }.as_bool(),
            "the window was destroyed on the way out"
        );
        let mut again = spawn(8, isolated("panic")).expect("a thread");
        window_of(&again);
        again.close();
        assert!(
            again.wait(Duration::from_secs(5)),
            "the class was unregistered"
        );
    }

    #[test]
    fn the_broadcast_leaves_out_this_process_and_the_guard() {
        let skip = [10, 20];
        assert!(!broadcast_target(10, &skip) && !broadcast_target(20, &skip));
        assert!(broadcast_target(30, &skip) && broadcast_target(0, &skip));
        assert!(broadcast_target(7, &[]));
    }

    #[test]
    fn a_host_window_is_the_class_of_the_taskbar_and_the_forward_policy_is_the_spikes() {
        assert_eq!(CLASS, "Shell_TrayWnd");
        assert!(
            policy::should_forward(policy::WM_COPYDATA)
                && policy::should_forward(policy::WM_COMMAND)
        );
        assert!(
            !policy::should_forward(0xC000),
            "TaskbarCreated itself never loops back to explorer"
        );
    }
}
