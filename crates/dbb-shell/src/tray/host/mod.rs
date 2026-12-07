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
//!   z-order change that can matter: a reorder in **explorer's process** (`EVENT_OBJECT_REORDER` with `idProcess`, made
//!   again when explorer restarts) or a foreground change (a click on the taskbar), handled a few milliseconds later by one
//!   timer. Not every process's reorders: that woke the thread about 130 times a second at idle. The wake-ups of the hooks
//!   are counted ([`Counters`]). Only a raise that is needed counts against the [`RaiseLimiter`], and none is limited while
//!   the re-add window of a broadcast is open (`steps::raise_verdict`).
//! * **An icon added to explorer is lost to us.** An app that re-adds its icon while explorer's window is above ours reaches
//!   explorer only. So every broadcast is made with our window first (`settle::ensure_first`), the lookup is checked right
//!   after it and by timers for about two seconds, and when explorer's window got above ours in that window the raise is
//!   followed by one more broadcast, at most [`RebroadcastGate::MAX_RETRIES`] per start. The icons held are logged when the
//!   window is over.
//! * **Explorer restarts while we host.** `TaskbarCreated` reaches our window too: the window is raised at once, explorer's
//!   window is looked up again, and one timer later `TaskbarCreated` is posted once more to the other programs (they
//!   re-added their icons to explorer's new taskbar first), with our window first and the same watch. It cannot loop: the
//!   broadcast skips this process and the guard, and a gate allows one start every [`RebroadcastGate::MIN_GAP_MS`].
//! * **Restore on every way out** ([`run_steps`]): the window is destroyed, the class unregistered and `TaskbarCreated` is
//!   sent to the other programs' windows (apps then add their icons to explorer again) when the loop ends, on a panic
//!   that unwinds, and on `WM_ENDSESSION`. A process that dies outright is covered by the guard (`DBB_TRAY_HOSTING`).
//! * **The broadcast skips this process and the guard**: the UI would register its app bars again, and the guard would
//!   take it for a new explorer and sweep. (`HWND_BROADCAST` reaches both.) It is made with `SendNotifyMessageW`, per
//!   window, and the windows that refuse it (UIPI) are counted and named in the log (`refusals`).
//! * **The explorer observer** (`observe`): a hook DLL on the thread of explorer's `Shell_TrayWnd` reports every tray call
//!   explorer receives, so an icon added to explorer before this host existed, or in a z-order gap, is held too. It is
//!   installed after the window exists and before the first broadcast, follows explorer to a new thread when it restarts, and
//!   is removed before the window is destroyed and before the last broadcast.
//! * **Dead apps.** A process of an icon is waited on (`RegisterWaitForSingleObject`, one wait per process, an event); when
//!   it ends, its icons go (the message is believed only when the process handle is signalled), and the wait goes with the
//!   last icon of the process. A window that goes away while its process lives is found the next time the UI reads the icons
//!   (`IsWindow`).
//!
//! Everything that touches untrusted data goes through `dbb_win::tray::payload::parse`; this file copies the bytes out of
//! the `COPYDATASTRUCT` (size capped first, and only for a tray message) and calls the pure code.
//!
//! * `mod.rs`: the constants, the handle and the thread of the host, the state of its window.
//! * `steps`: the sequence of a host's life (pure, tested with a fake), the raise limiter and the broadcast gate.
//! * `win32`: the steps with Win32 calls (class, window, hook, destroy). `explorer`: explorer's window, the z-order and the
//!   `TaskbarCreated` broadcast. `settle`: the broadcast with our window first and the watch of the re-add window after it.
//! * `observe`: the explorer observer; `refusals`: the windows that refused `TaskbarCreated`.
//! * `restore`: the saved icons put back once per start, when the re-add window is over (apps that ignore `TaskbarCreated`).
//! * `forward`: the calls handed on to explorer and the `WM_COPYDATA` of the apps. `messages`: the process waits and the
//!   window procedure.

mod explorer;
mod forward;
mod messages;
mod observe;
mod refusals;
mod restore;
mod settle;
mod steps;
mod taskbar_pos;
mod win32;

pub use explorer::find_explorer_tray;
use steps::{run_steps, OncePerPid, RaiseLimiter, RebroadcastGate};

pub use messages::set_window_rect;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use super::icons::Cache;
use forward::MAX_FORWARD_DEPTH;
use win32::Win32Steps;
use windows::Win32::Foundation::{
    CloseHandle, E_ACCESSDENIED, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
use windows::Win32::UI::Accessibility::HWINEVENTHOOK;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowThreadProcessId, PostThreadMessageW, SetTimer, WM_APP, WM_QUIT,
};

/// The class every app looks the taskbar up by.
pub const CLASS: &str = "Shell_TrayWnd";
/// `COPYDATASTRUCT.dwData` of a tray message (confirmed live: assumption A1 of the S3 spike).
const DW_DATA_TRAY: usize = 1;
/// `COPYDATASTRUCT.dwData` of an app bar call (`SHAppBarMessage`; `dbb_taskbar::os::windows::appbar_wire`).
const DW_DATA_APPBAR: usize = 0;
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
/// After `TaskbarCreated` (explorer restarted) the broadcast is made again this long later: apps have re-added their icons
/// to the new taskbar by then, and our window is above it.
const REBROADCAST_AFTER_RESTART_MS: u32 = 400;
/// Process waits at most (one per process that owns an icon).
const MAX_WATCHES: usize = 256;
/// Parse failures written to the log before it goes quiet (the count is kept).
const MAX_PARSE_LOGS: u32 = 8;

const TIMER_RAISE: usize = 1;
/// The checks of the re-add window after a broadcast (`settle`, `steps::SETTLE_CHECKS_MS`).
const TIMER_SETTLE: usize = 2;
const TIMER_RESTART: usize = 4;
/// The write of the remembered icon order (`tray::save_order`), one shot.
const TIMER_ORDER: usize = 8;
/// The write of the held icons (`tray::saved::save_snapshot`), one shot.
const TIMER_SNAPSHOT: usize = 16;
/// The next step of the restore pass (`restore::on_timer`), one shot: one saved icon is looked at per step.
const TIMER_RESTORE: usize = 32;
/// A new icon identity is written this long after the first of a burst: the apps that add together (after a restart of the
/// host, all of them) go in one write.
const ORDER_SAVE_DELAY_MS: u32 = 2000;
/// The same for the icons file: a change the restore needs is written this long after the first of a burst.
const SNAPSHOT_SAVE_DELAY_MS: u32 = 3000;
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
/// The one-shot timer of the order file's write is armed.
static ORDER_ARMED: AtomicBool = AtomicBool::new(false);
/// The one-shot timer of the icons file's write is armed.
static SNAPSHOT_ARMED: AtomicBool = AtomicBool::new(false);
/// The id of the registered message `TaskbarCreated` (0 until the first host is made).
static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);
/// The host's thread (0 when none), for a panic caught on another thread (the process wait's callback): it ends the loop.
static HOST_TID: AtomicU32 = AtomicU32::new(0);

/// Arms the one-shot timer that writes the icon order file ([`ORDER_SAVE_DELAY_MS`] later), unless it is armed already. Called
/// on the host's thread, which owns the window (a timer can only be set from it).
pub(crate) fn arm_order_save() {
    arm_once(&ORDER_ARMED, TIMER_ORDER, ORDER_SAVE_DELAY_MS);
}

/// Arms the one-shot timer that writes the icons file ([`SNAPSHOT_SAVE_DELAY_MS`] later), unless it is armed already. Called on
/// the host's thread, like [`arm_order_save`].
pub(crate) fn arm_snapshot_save() {
    arm_once(&SNAPSHOT_ARMED, TIMER_SNAPSHOT, SNAPSHOT_SAVE_DELAY_MS);
}

fn arm_once(armed: &AtomicBool, timer: usize, delay_ms: u32) {
    let ours = HOST_HWND.load(Ordering::Acquire);
    if ours != 0 && !armed.swap(true, Ordering::AcqRel) {
        // SAFETY: a timer of our own window, set on the thread that owns it.
        if unsafe { SetTimer(Some(hwnd_of(ours)), timer, delay_ms, None) } == 0 {
            // No timer was made, so none will fire to clear the flag: the next change may try again.
            armed.store(false, Ordering::Release);
        }
    }
}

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
    /// Tests: an isolated host with `forward_to` puts these icons back when `restore::run_pending` runs (a real host reads
    /// the icons file; an isolated one never does).
    pub restore: Option<dbb_win::tray::saved::SavedSet>,
    /// Tests: an isolated host hooks this thread (a window of class `Shell_TrayWnd` made by the test) with the built DLL
    /// (`observe_dll`, copied into `observe_cache`). Without it an isolated host installs no hook.
    pub observe_thread: Option<u32>,
    pub observe_dll: Option<std::path::PathBuf>,
    pub observe_cache: Option<std::path::PathBuf>,
}

/// What the host's thread counts, for the log when it stops and for the owner's measurements (`DBB_TRACE` shows the hook's
/// wake-ups per second as `tray-reorder`).
#[derive(Debug, Default)]
pub struct Counters {
    /// Calls of the reorder hook (explorer's process only): each one wakes the thread (the desktop's order changed, or
    /// another window's did).
    pub reorder_events: AtomicU32,
    /// Calls of the foreground hook (every process): each one wakes the thread and arms the check.
    pub foreground_events: AtomicU32,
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
    /// The explorer observer (`observe`): calls explorer received that were applied; our own forwards it dropped; reports
    /// older than a call that reached us (dropped); reports lost because the queue was full; reports that came after the hook
    /// stopped waiting for them and were not our own forwards (dropped, never applied); hooks installed (the start's and one
    /// per explorer restart); windows that refused a `TaskbarCreated` with `ERROR_ACCESS_DENIED` (UIPI).
    pub observed: AtomicU32,
    pub own_dropped: AtomicU32,
    pub stale_dropped: AtomicU32,
    pub observed_lost: AtomicU32,
    pub observed_late: AtomicU32,
    pub hook_installs: AtomicU32,
    pub uipi_refused: AtomicU32,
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
    /// Explorer's taskbar window and process as the start or the last restart saw them (`(0, 0)`: none). Unlike `explorer`
    /// (a cache a forward refreshes), only a restart changes it: a `TaskbarCreated` is explorer's when this is not what
    /// `find_explorer_tray` returns (`explorer::is_restart`).
    seen_explorer: (isize, u32),
    cache: Cache,
    watches: HashMap<u32, Watch>,
    limiter: RaiseLimiter,
    gate: RebroadcastGate,
    /// The processes whose adopted icon already got its own `TaskbarCreated` in this start.
    reannounced: OncePerPid,
    /// The re-add window of a broadcast is open: the index in `steps::SETTLE_CHECKS_MS` of the check the timer runs next.
    settle: Option<usize>,
    parse_errors: u32,
    /// Calls are handed on to a window (explorer's, or `fixed_target`): not in an isolated host.
    forward: bool,
    /// Tests: forward to this window.
    fixed_target: Option<isize>,
    /// The real host (not isolated): it raises its window and broadcasts.
    real: bool,
    /// The icons of the last run still to be put back, once, when the start's re-add window is over (`restore::run_pending`);
    /// `None` once done, after an explorer restart (every app adds its icon again by itself then), and in a host that has
    /// nothing to ask.
    restore: Option<dbb_win::tray::saved::SavedSet>,
    /// The restore pass that is running: one saved icon per step (`restore::on_timer`), so the messages posted to the window
    /// (a process that ended, a stop) are handled between two probes.
    restore_pass: Option<restore::Pass>,
    /// The host tells apps `TaskbarCreated` for an icon it took without their add (`forward::tell_once`): the real host, and
    /// a test host that restores.
    announce: bool,
    /// The processes the broadcast leaves out.
    skip: Vec<u32>,
    /// The system asked whether the session may end (`WM_QUERYENDSESSION`): a `WM_ENDSESSION` after it is the system's.
    ending: bool,
    start: Instant,
    /// The `EVENT_OBJECT_REORDER` hook, for explorer's process only, and the pid it listens to (0: no hook).
    reorder_hook: Option<HWINEVENTHOOK>,
    reorder_pid: u32,
    /// The `EVENT_SYSTEM_FOREGROUND` hook (every process).
    foreground_hook: Option<HWINEVENTHOOK>,
    /// The explorer observer (`observe`): its thread, the queue it fills (`WM_APP_OBSERVED` says it did), and the last direct
    /// call of each icon, which orders the two inputs.
    observer: Option<observe::Observer>,
    observed_rx: Option<mpsc::Receiver<observe::Observed>>,
    stamps: observe::Stamps,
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

#[cfg(test)]
mod tests;
