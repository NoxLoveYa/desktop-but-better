//! The Win32 side of the tray host (docs/shell-design.md 6.5, option T1): a thread that owns a top-level window of class
//! `Shell_TrayWnd`, answers the apps' `Shell_NotifyIcon` calls (`WM_COPYDATA`) before explorer's taskbar does, keeps the
//! icons in the model, and hands every call on to explorer's own window so explorer's tray stays consistent.
//!
//! * **Own thread.** An app waits in its `Shell_NotifyIcon` call until we answer, and we wait for explorer (up to
//!   [`FORWARD_TIMEOUT_MS`]). That never happens on the UI thread: the host's thread has the window and its message loop;
//!   the UI is woken through `msgs::post_tray` (coalesced) and reads copies of the model.
//! * **Explorer's window is found by process**, never by `FindWindow`: the `Shell_TrayWnd` owned by the process of the
//!   shell window. (`FindWindow` would return ours.)
//! * **Order of the windows.** Apps look the taskbar up with `FindWindow`, which returns the first match in z-order. Our
//!   window is topmost like explorer's and is put above it when the host starts, and again whenever the desktop reports a
//!   z-order change (`EVENT_OBJECT_REORDER`, one hook on this thread, handled a few milliseconds later by one timer and
//!   rate-limited), plus two one-shot checks after the broadcast. Nothing polls.
//! * **Restore on every way out** ([`run_steps`]): the window is destroyed, the class unregistered and `TaskbarCreated` is
//!   posted to the other programs' windows (apps then add their icons to explorer again) when the loop ends, on a panic
//!   that unwinds, and on `WM_ENDSESSION`. A process that dies outright is covered by the guard (`DBB_TRAY_HOSTING`).
//! * **The broadcast skips this process and the guard**: the UI would register its app bars again, and the guard would
//!   take it for a new explorer and sweep. (`HWND_BROADCAST` reaches both.)
//! * **Dead apps.** A process of an icon is waited on (`RegisterWaitForSingleObject`, one wait per process, an event); when
//!   it ends, its icons go. A window that goes away while its process lives is found the next time the UI reads the icons
//!   (`IsWindow`).
//!
//! Everything that touches untrusted data goes through `dbb_win::tray::payload::parse`; this file copies the bytes out of
//! the `COPYDATASTRUCT` (size capped first) and calls the pure code.

use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use dbb_win::tray::payload::{self, Packet, NIF_ICON, NIM_ADD, NIM_MODIFY};
use dbb_win::tray::policy;
use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    OpenProcess, RegisterWaitForSingleObject, UnregisterWaitEx, PROCESS_SYNCHRONIZE, WORKER_THREAD_FLAGS,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows, FindWindowExW, FindWindowW, GetDesktopWindow,
    GetMessageW, GetShellWindow, GetWindowThreadProcessId, InSendMessageEx, IsWindow, KillTimer, PostMessageW, PostQuitMessage,
    RegisterClassExW, RegisterWindowMessageW, SendMessageTimeoutW, SetTimer, SetWindowPos, TranslateMessage, UnregisterClassW,
    HWND_MESSAGE, HWND_TOPMOST, MSG, SMTO_ABORTIFHUNG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WM_APP, WM_CLOSE, WM_DESTROY, WM_ENDSESSION,
    WM_QUERYENDSESSION, WM_TIMER, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use super::icons::{self, Cache};

/// The class every app looks the taskbar up by.
pub const CLASS: &str = "Shell_TrayWnd";
/// `COPYDATASTRUCT.dwData` of a tray message (confirmed live: assumption A1 of the S3 spike).
const DW_DATA_TRAY: usize = 1;
/// Timeout of one forwarded message. Our thread waits meanwhile (the app that called waits for us), so it is short.
const FORWARD_TIMEOUT_MS: u32 = 2000;
/// Longest a stop waits for the thread to end, when asked to wait (the end of the process).
pub const STOP_WAIT: Duration = Duration::from_millis(1500);
/// How long the thread may take to make its window (it is a class registration and a window).
const START_WAIT: Duration = Duration::from_secs(5);
/// A z-order event is handled this long after the first of a burst.
const RAISE_DEBOUNCE_MS: u32 = 25;
/// The two checks after the first broadcast (apps re-add their icons in the first fraction of a second).
const RAISE_AFTER_BROADCAST_MS: [u32; 2] = [60, 400];
/// Process waits at most (one per process that owns an icon).
const MAX_WATCHES: usize = 256;
/// Parse failures written to the log before it goes quiet (the count is kept).
const MAX_PARSE_LOGS: u32 = 8;

const TIMER_RAISE: usize = 1;
const TIMER_RAISE_A: usize = 2;
const TIMER_RAISE_B: usize = 3;
/// Posted to our window by the wait of a process that ended: `wParam` = its pid.
const WM_APP_PROCESS_EXIT: u32 = WM_APP + 1;

/// The host window, for the callbacks of other threads (the process waits, the WinEvent hook).
static HOST_HWND: AtomicIsize = AtomicIsize::new(0);
/// The debounce timer of the z-order check is armed.
static RAISE_ARMED: AtomicBool = AtomicBool::new(false);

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

// --- the sequence of a host's life (pure: tested with a fake) ----------------------------------------------------------

/// What a host does, in the order [`run_steps`] calls them.
pub trait Steps {
    /// Makes the window (and what lives with it). Nothing exists when this fails.
    fn create(&mut self) -> Result<(), String>;
    /// Puts the window above explorer's in the z-order.
    fn raise(&mut self);
    /// Tells the other programs to add their icons again.
    fn broadcast(&mut self);
    /// Answers messages until the host is asked to end.
    fn pump(&mut self);
    /// Destroys the window and what lives with it.
    fn destroy(&mut self);
}

/// Create, raise, broadcast, pump; then, however the pump ended (also a panic that unwinds), destroy and broadcast again:
/// apps go back to explorer. The second broadcast is after the window is gone, or they would add their icons to us again.
pub fn run_steps(steps: &mut impl Steps) -> Result<(), String> {
    steps.create()?;
    struct Restore<'a, S: Steps>(&'a mut S);
    impl<S: Steps> Drop for Restore<'_, S> {
        fn drop(&mut self) {
            self.0.destroy();
            self.0.broadcast();
        }
    }
    let guard = Restore(steps);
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
        while self.times.front().is_some_and(|t| now.saturating_sub(*t) >= Self::WINDOW_MS) {
            self.times.pop_front();
        }
        if self.times.len() >= Self::MAX {
            return false;
        }
        self.times.push_back(now);
        true
    }
}

/// A window of process `pid` is told `TaskbarCreated` unless it is one of `skip`'s.
pub fn broadcast_target(pid: u32, skip: &[u32]) -> bool {
    !skip.contains(&pid)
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
}

/// A running host: its window and its thread.
pub struct HostHandle {
    hwnd: isize,
    done: mpsc::Receiver<()>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl HostHandle {
    /// Asks the window to close. It destroys itself, unregisters its class and posts `TaskbarCreated` on its own thread.
    pub fn close(&self) {
        // SAFETY: a plain post; a window that is gone fails harmlessly.
        let _ = unsafe { PostMessageW(Some(hwnd_of(self.hwnd)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }

    /// Waits for the thread to end, at most `wait`. `true` when it has.
    pub fn wait(&mut self, wait: Duration) -> bool {
        let ended = !matches!(self.done.recv_timeout(wait), Err(mpsc::RecvTimeoutError::Timeout));
        if ended {
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
        ended
    }
}

/// Starts the host's thread and waits until its window exists (or it failed).
pub fn spawn(opts: Options) -> Result<HostHandle, String> {
    let (ready_tx, ready_rx) = mpsc::channel::<Result<isize, String>>();
    let (done_tx, done_rx) = mpsc::channel::<()>();
    let thread = std::thread::Builder::new()
        .name("tray-host".into())
        .spawn(move || {
            let mut steps = Win32Steps::new(opts, ready_tx.clone());
            if let Err(e) = run_steps(&mut steps) {
                let _ = ready_tx.send(Err(e));
            }
            let _ = done_tx.send(());
        })
        .map_err(|e| format!("tray host thread: {e}"))?;
    match ready_rx.recv_timeout(START_WAIT) {
        Ok(Ok(hwnd)) => Ok(HostHandle { hwnd, done: done_rx, thread: Some(thread) }),
        Ok(Err(e)) => Err(e),
        Err(_) => Err("tray host thread did not make its window in time".into()),
    }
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
    parse_errors: u32,
    /// Calls are handed on to explorer (not in an isolated host).
    forward: bool,
    start: Instant,
    reorder_hook: Option<HWINEVENTHOOK>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Runs `f` on the state unless it is borrowed already (a message sent to us while we forward).
fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

struct Win32Steps {
    ready: mpsc::Sender<Result<isize, String>>,
    class: Vec<u16>,
    hwnd: Option<HWND>,
    /// Processes the broadcast leaves out: this one and the guard. Kept here, not in the state: the last broadcast comes
    /// after `destroy` has cleared the state.
    skip: Vec<u32>,
    isolated: bool,
}

impl Win32Steps {
    fn new(opts: Options, ready: mpsc::Sender<Result<isize, String>>) -> Self {
        let mut skip = opts.skip_pids;
        skip.push(std::process::id());
        let isolated = opts.isolated_class.is_some();
        let class = wide(opts.isolated_class.as_deref().unwrap_or(CLASS));
        Self { ready, class, hwnd: None, skip, isolated }
    }
}

impl Steps for Win32Steps {
    fn create(&mut self) -> Result<(), String> {
        RAISE_ARMED.store(false, Ordering::Release);
        // SAFETY: no arguments.
        let inst = unsafe { GetModuleHandleW(None) }.map_err(|e| format!("GetModuleHandle: {e}"))?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: inst.into(),
            lpszClassName: PCWSTR(self.class.as_ptr()),
            ..Default::default()
        };
        // SAFETY: `wc` and the class name outlive the call.
        if unsafe { RegisterClassExW(&wc) } == 0 {
            return Err(format!("RegisterClassEx({CLASS}): {}", windows::core::Error::from_thread()));
        }
        // An empty title and a hidden, unowned popup that is not in the shell process: the guard (`discover()`) and the
        // window model ignore it. 1 x 1 at 0,0: it is never shown.
        // SAFETY: the class is registered; every pointer outlives the call.
        let made = unsafe {
            CreateWindowExW(
                if self.isolated { WS_EX_NOACTIVATE } else { WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE },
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
        let explorer = if self.isolated { 0 } else { find_explorer_tray(raw(hwnd)).map_or(0, |(h, _)| h) };
        // One hook for the z-order of the desktop's windows, on this thread (it pumps messages): out of context, so the
        // callback runs here, between two messages. Our own process's windows are skipped.
        let hook = (!self.isolated)
            .then(|| {
                // SAFETY: a plain call; the callback is a plain function that only arms a timer.
                unsafe {
                    SetWinEventHook(EVENT_OBJECT_REORDER, EVENT_OBJECT_REORDER, None, Some(on_reorder), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)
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
            parse_errors: 0,
            forward: !self.isolated,
            start: Instant::now(),
            reorder_hook: hook,
        };
        STATE.with(|s| *s.borrow_mut() = Some(state));
        log::info!("tray host: window {:#x} (class {CLASS}), explorer's tray window {explorer:#x}", raw(hwnd));
        let _ = self.ready.send(Ok(raw(hwnd)));
        Ok(())
    }

    fn raise(&mut self) {
        let Some(h) = self.hwnd.filter(|_| !self.isolated) else { return };
        raise_to_top(raw(h));
        for (id, ms) in [TIMER_RAISE_A, TIMER_RAISE_B].into_iter().zip(RAISE_AFTER_BROADCAST_MS) {
            // SAFETY: one-shot timers on our own window, killed when they fire.
            unsafe { SetTimer(Some(h), id, ms, None) };
        }
    }

    fn broadcast(&mut self) {
        if self.isolated {
            return;
        }
        let ok = broadcast_taskbar_created(&self.skip);
        log::info!("tray host: TaskbarCreated broadcast {}", if ok { "posted" } else { "failed" });
    }

    fn pump(&mut self) {
        let mut msg = MSG::default();
        // SAFETY: the standard message loop of the window's thread; `msg` outlives the calls.
        unsafe {
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    fn destroy(&mut self) {
        HOST_HWND.store(0, Ordering::Release);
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
        log::info!("tray host: window destroyed, class unregistered");
    }
}

// --- explorer, z-order ----------------------------------------------------------------------------------------------

/// Explorer's own `Shell_TrayWnd`: the one owned by the process of the shell (desktop) window, never `skip` (ours).
pub fn find_explorer_tray(skip: isize) -> Option<(isize, u32)> {
    // SAFETY: no arguments.
    let shell = raw(unsafe { GetShellWindow() });
    if shell == 0 {
        return None;
    }
    let shell_pid = pid_of(shell);
    if shell_pid == 0 {
        return None;
    }
    let class = wide(CLASS);
    let mut prev: Option<HWND> = None;
    for _ in 0..64 {
        // SAFETY: `class` is NUL-terminated and outlives the call.
        match unsafe { FindWindowExW(None, prev, PCWSTR(class.as_ptr()), PCWSTR::null()) } {
            Ok(h) if !h.0.is_null() => {
                if raw(h) != skip && pid_of(raw(h)) == shell_pid {
                    return Some((raw(h), shell_pid));
                }
                prev = Some(h);
            }
            _ => break,
        }
    }
    None
}

/// What `FindWindow("Shell_TrayWnd")` returns now: the window an app that looks the taskbar up reaches first.
fn first_tray() -> isize {
    let class = wide(CLASS);
    // SAFETY: `class` is NUL-terminated and outlives the call.
    unsafe { FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) }.map(raw).unwrap_or(0)
}

fn raise_to_top(ours: isize) -> bool {
    // SAFETY: our own window; no activation, no move, no resize.
    unsafe { SetWindowPos(hwnd_of(ours), Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) }.is_ok()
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
unsafe extern "system" fn on_reorder(_hook: HWINEVENTHOOK, _event: u32, hwnd: HWND, _object: i32, _child: i32, _thread: u32, _time: u32) {
    // SAFETY: a plain call.
    if hwnd != unsafe { GetDesktopWindow() } {
        return;
    }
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

// --- the window procedure -------------------------------------------------------------------------------------------

/// Send `msg` to explorer's tray with a timeout and return its result. `None`: no explorer window, or no answer.
fn forward(msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let target = with_state(|s| {
        if !s.forward {
            return 0;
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
        return unsafe { PostMessageW(Some(target), msg, wp, lp) }.is_ok().then_some(LRESULT(0));
    }
    let mut result = 0usize;
    // SAFETY: for `WM_COPYDATA` `lp` is the `COPYDATASTRUCT` the system gave us, valid until we return; the system copies it
    // again for the target process. `result` outlives the call.
    let r = unsafe { SendMessageTimeoutW(target, msg, wp, lp, SMTO_ABORTIFHUNG, FORWARD_TIMEOUT_MS, Some(&mut result)) };
    (r.0 != 0).then_some(LRESULT(result as isize))
}

/// One `WM_COPYDATA`: copy the bytes out, understand them, keep the icon, hand the call on to explorer.
fn on_copydata(wp: WPARAM, lp: LPARAM) -> LRESULT {
    let cds = lp.0 as *const COPYDATASTRUCT;
    let mut handled = false;
    if !cds.is_null() {
        // SAFETY: for `WM_COPYDATA` the system passes a valid `COPYDATASTRUCT` whose `lpData` addresses `cbData` readable bytes
        // for the duration of this call. The size is capped before the slice is made; the bytes are copied out.
        let (dw, bytes) = unsafe {
            let c = &*cds;
            let len = c.cbData as usize;
            if c.lpData.is_null() || len == 0 || len > payload::MAX_PAYLOAD {
                (c.dwData, Vec::new())
            } else {
                (c.dwData, std::slice::from_raw_parts(c.lpData as *const u8, len).to_vec())
            }
        };
        if dw == DW_DATA_TRAY {
            match payload::parse(&bytes) {
                Ok(p) => handled = handle_packet(&p),
                Err(e) => note_parse_error(&e.to_string(), bytes.len()),
            }
        }
    }
    // Explorer gets the original call whatever we made of it: an unknown layout never breaks an app's icon.
    match forward(policy::WM_COPYDATA, wp, lp) {
        Some(r) => r,
        // No explorer to ask (it is starting, or gone): the answer is ours.
        None => LRESULT(isize::from(handled)),
    }
}

fn note_parse_error(why: &str, len: usize) {
    with_state(|s| {
        s.parse_errors += 1;
        if s.parse_errors <= MAX_PARSE_LOGS {
            log::warn!("tray host: payload not understood ({why}, {len} bytes); explorer still gets it");
        }
    });
}

/// Keeps what a call means: the picture, the table, the wait on the app's process. `true` when the call was one we hold.
fn handle_packet(p: &Packet) -> bool {
    let n = &p.nid;
    let wants_icon = matches!(p.message, NIM_ADD | NIM_MODIFY) && n.flags & NIF_ICON != 0 && n.hicon != 0;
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
    if pid != 0 && matches!(p.message, NIM_ADD) {
        watch_process(pid);
    }
    use dbb_win::tray::table::Outcome;
    matches!(applied.outcome, Outcome::Added | Outcome::Modified | Outcome::Deleted | Outcome::Focus | Outcome::VersionSet(_))
}

// --- apps that end -------------------------------------------------------------------------------------------------------

/// Waits on `pid` (once): when it ends, `WM_APP_PROCESS_EXIT` comes to our window and its icons go. A process that cannot
/// be opened (an elevated app) is not waited on; its icons go when their window does (`IsWindow`, on the UI's next read).
fn watch_process(pid: u32) {
    let ours = HOST_HWND.load(Ordering::Acquire);
    if ours == 0 || with_state(|s| s.watches.contains_key(&pid) || s.watches.len() >= MAX_WATCHES) != Some(false) {
        return;
    }
    // SAFETY: a plain call; the handle is closed in `end_watch`.
    let Ok(process) = (unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }) else { return };
    let mut wait = HANDLE::default();
    // SAFETY: the callback is a plain function that only posts a message; the context is the pid by value.
    let registered = unsafe {
        RegisterWaitForSingleObject(&mut wait, process, Some(on_process_exit), Some(pid as usize as *const c_void), u32::MAX, WORKER_THREAD_FLAGS(0x0000_0008))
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

/// Runs on a thread-pool thread when a watched process ended.
unsafe extern "system" fn on_process_exit(ctx: *mut c_void, _timed_out: bool) {
    let ours = HOST_HWND.load(Ordering::Acquire);
    if ours != 0 {
        // SAFETY: a plain post; a window that is gone fails harmlessly.
        let _ = unsafe { PostMessageW(Some(hwnd_of(ours)), WM_APP_PROCESS_EXIT, WPARAM(ctx as usize), LPARAM(0)) };
    }
}

/// Releases a wait and the process handle. `blocking`: wait for a callback that may be running (the host ends).
fn end_watch(w: Watch, blocking: bool) {
    // SAFETY: the handles came from `RegisterWaitForSingleObject` and `OpenProcess` and are released once.
    unsafe {
        let _ = UnregisterWaitEx(w.wait, if blocking { Some(INVALID_HANDLE_VALUE) } else { None });
        let _ = CloseHandle(w.process);
    }
}

fn on_process_ended(pid: u32) {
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
    forward(msg, wp, lp).unwrap_or(LRESULT(0))
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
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
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            // SAFETY: closes our own window on its own thread.
            unsafe { DestroyWindow(h).ok() };
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: ends the message loop of this thread.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => {
            if wp.0 != 0 {
                // SAFETY: closes our own window on its own thread.
                unsafe { DestroyWindow(h).ok() };
            }
            LRESULT(0)
        }
        _ => on_other(h, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::{catch_unwind, AssertUnwindSafe};

    #[derive(Default)]
    struct Fake {
        log: Vec<&'static str>,
        fail_create: bool,
        panic_in_pump: bool,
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
    fn a_host_creates_raises_and_tells_the_apps_then_undoes_it_in_that_order() {
        let mut f = Fake::default();
        run_steps(&mut f).unwrap();
        // The window is above explorer's before the apps are told, and gone before they are told again.
        assert_eq!(f.log, ["create", "raise", "broadcast", "pump", "destroy", "broadcast"]);
    }

    #[test]
    fn a_host_that_could_not_make_its_window_broadcasts_nothing() {
        let mut f = Fake { fail_create: true, ..Fake::default() };
        assert_eq!(run_steps(&mut f), Err("no window".into()));
        assert_eq!(f.log, ["create"], "nothing was changed, so nothing is undone");
    }

    #[test]
    fn a_panic_in_the_loop_still_destroys_the_window_and_tells_the_apps_to_go_back_to_explorer() {
        let mut f = Fake { panic_in_pump: true, ..Fake::default() };
        let r = catch_unwind(AssertUnwindSafe(|| {
            let _ = run_steps(&mut f);
        }));
        assert!(r.is_err());
        assert_eq!(f.log, ["create", "raise", "broadcast", "pump", "destroy", "broadcast"]);
    }

    #[test]
    fn the_window_is_raised_only_when_another_tray_window_comes_first() {
        assert!(!needs_raise(0x10, 0x10), "ours is first");
        assert!(needs_raise(0x20, 0x10), "explorer's is above");
        assert!(!needs_raise(0, 0x10), "no tray window found at all: nothing to fix");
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
            assert!(spaced.allow(k * 500), "a raise every half second is never limited");
        }
    }

    /// The real window code on a message-only window of a private class: another thread sends synthetic `Shell_NotifyIcon`
    /// calls, the model follows, the stop leaves nothing. Explorer is never asked and nobody is told (`isolated_class`).
    #[test]
    fn an_isolated_host_window_takes_calls_from_another_thread_into_the_model_and_ends_cleanly() {
        use dbb_win::tray::payload::synth::{build, Spec};
        use dbb_win::tray::payload::{NIF_MESSAGE, NIF_STATE, NIF_TIP, NIM_DELETE, NIM_SETVERSION};
        use dbb_win::tray::table::NIS_HIDDEN;
        use windows::Win32::UI::WindowsAndMessaging::{LoadIconW, SendMessageW, IDI_APPLICATION};

        let class = format!("dbb_tray_host_test_{}", std::process::id());
        let mut host = spawn(Options { isolated_class: Some(class), ..Options::default() }).expect("a message-only window");
        let ours = hwnd_of(host.hwnd);
        // SAFETY: a plain query of a window we made.
        assert!(unsafe { IsWindow(Some(ours)) }.as_bool());
        let send = |dw: usize, bytes: &[u8]| -> isize {
            let cds = COPYDATASTRUCT { dwData: dw, cbData: bytes.len() as u32, lpData: bytes.as_ptr() as *mut c_void };
            // SAFETY: `cds` and `bytes` outlive the call; `SendMessage` returns after the window procedure has run.
            unsafe { SendMessageW(ours, policy::WM_COPYDATA, Some(WPARAM(0x1234)), Some(LPARAM(&cds as *const _ as isize))) }.0
        };
        // SAFETY: a stock icon handle needs no cleanup.
        let icon = unsafe { LoadIconW(None, IDI_APPLICATION) }.expect("a stock icon").0 as isize;
        // The call names our own window, so its process is this one (it is waited on and ends with the test).
        let base = Spec { hwnd: host.hwnd, uid: 1, hicon: icon, tip: "isolated".to_owned(), ..Spec::default() };

        assert_eq!(crate::tray::visible_count(), 0);
        assert_eq!(send(DW_DATA_TRAY, &build(&base)), 1, "an add is held (explorer is not asked, the answer is ours)");
        let icons = crate::tray::snapshot();
        assert_eq!(icons.len(), 1);
        assert_eq!((icons[0].uid, icons[0].tip.as_str(), icons[0].version), (1, "isolated", 0));
        assert!(icons[0].image.as_ref().is_some_and(|i| i.w > 0 && i.rgba.len() as u32 == i.w * i.h * 4), "the picture was read while the call waited");
        assert_eq!(icons[0].pid, std::process::id());

        assert_eq!(send(DW_DATA_TRAY, &build(&Spec { message: NIM_SETVERSION, version_or_timeout: 4, ..base.clone() })), 1);
        assert_eq!(crate::tray::snapshot()[0].version, 4);
        let tip = Spec { message: dbb_win::tray::payload::NIM_MODIFY, flags: NIF_TIP, tip: "new tip".to_owned(), ..base.clone() };
        assert_eq!(send(DW_DATA_TRAY, &build(&tip)), 1);
        assert_eq!(crate::tray::snapshot()[0].tip, "new tip");
        let hide = Spec { message: dbb_win::tray::payload::NIM_MODIFY, flags: NIF_STATE | NIF_MESSAGE, state: NIS_HIDDEN, state_mask: NIS_HIDDEN, ..base.clone() };
        assert_eq!(send(DW_DATA_TRAY, &build(&hide)), 1);
        assert_eq!(crate::tray::visible_count(), 0, "hidden by the app: kept, not listed");

        // Calls that are not understood change nothing and are answered FALSE; none of them stops the window.
        let mut bad = build(&base);
        bad.truncate(100);
        assert_eq!(send(DW_DATA_TRAY, &bad), 0, "truncated");
        assert_eq!(send(DW_DATA_TRAY, &[]), 0, "empty");
        assert_eq!(send(0, &[1, 2, 3, 4, 5, 6, 7, 8]), 0, "an app bar message is not ours to hold");
        assert_eq!(send(DW_DATA_TRAY, &build(&Spec { message: NIM_DELETE, uid: 99, ..base.clone() })), 0, "an icon we do not know");

        assert_eq!(send(DW_DATA_TRAY, &build(&Spec { message: NIM_DELETE, ..base.clone() })), 1);
        assert_eq!(crate::tray::snapshot().len(), 0);
        assert_eq!(send(DW_DATA_TRAY, &build(&base)), 1);
        assert_eq!(crate::tray::visible_count(), 1);

        // The stop: the window is gone, the class is free again, the model is empty.
        host.close();
        assert!(host.wait(Duration::from_secs(5)), "the thread ended");
        // SAFETY: a plain query.
        assert!(!unsafe { IsWindow(Some(ours)) }.as_bool());
        assert_eq!(crate::tray::visible_count(), 0, "the icons go with the window");
        let again = spawn(Options { isolated_class: Some(format!("dbb_tray_host_test_{}", std::process::id())), ..Options::default() });
        let mut again = again.expect("the class was unregistered");
        again.close();
        assert!(again.wait(Duration::from_secs(5)));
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
        assert!(policy::should_forward(policy::WM_COPYDATA) && policy::should_forward(policy::WM_COMMAND));
        assert!(!policy::should_forward(0xC000), "TaskbarCreated itself never loops back to explorer");
    }
}
