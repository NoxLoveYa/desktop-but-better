//! The one mouse hook of the launcher over a fullscreen app (docs/shell-design.md 4.4): a `WH_MOUSE_LL` hook that exists
//! only while the launcher's panel is open or a summon is active ([`wanted`]), so the bars and the panel follow the
//! cursor from monitor to monitor and a click into the game ends the summon. None at rest, no polling.
//!
//! The hook runs on a thread of its own with a message loop of its own, so a UI thread that is busy (a GPU warm-up)
//! never makes Windows drop it and never lags the mouse. The thread runs at time-critical priority, because Windows
//! removes a low-level hook that misses its `LowLevelHooksTimeout` without telling anyone (no call or message reports it,
//! so none is polled for: the thread's priority is the defence). Its procedure does almost nothing and never blocks:
//!
//! * a move that is outside the rectangle it was aimed at (the monitor the cursor was on, [`sync`]) posts one
//!   `WM_APP_FOREGROUND` and stays quiet until it is aimed again, so a cursor that crosses a monitor costs one message;
//!   it stores where it saw the crossing ([`take_crossing`]), because `GetCursorPos` may still say the old place;
//! * a button press records where it landed and posts the same message.
//!
//! The UI thread reads the cursor itself, aims the hook at the monitor it found ([`sync`]) and takes the press
//! ([`take_press`]). The procedure never moves the cursor and never sends input; every event passes on.

use std::cell::{Cell, RefCell};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU32, AtomicU8, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{
    GetCurrentProcessId, GetCurrentThread, GetCurrentThreadId, SetThreadPriority,
    THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, GetWindowThreadProcessId, PeekMessageW, PostThreadMessageW,
    SetWindowsHookExW, UnhookWindowsHookEx, WindowFromPoint, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE,
    WH_MOUSE_LL, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_QUIT, WM_RBUTTONDOWN, WM_USER,
    WM_XBUTTONDOWN,
};

use crate::bar::Rect;

/// `HC_ACTION`: the hook code that carries an event.
const HC_ACTION: i32 = 0;
/// The longest the UI waits for the hook thread to install the hook (a thread start and one call: well under a
/// millisecond, so this is the UI's worst stall and not its usual one).
const READY_MS: u64 = 100;
/// No press waits.
const NO_PRESS: i64 = i64::MIN;

/// The rectangle the hook compares the cursor to (left, top, right, bottom).
static AIM: [AtomicI32; 4] = [
    AtomicI32::new(0),
    AtomicI32::new(0),
    AtomicI32::new(0),
    AtomicI32::new(0),
];
/// The cursor left the aimed rectangle and the UI was told; the next aim clears it.
static LEFT: AtomicBool = AtomicBool::new(false);
/// The last button press, packed by [`pack`].
static PRESS: AtomicI64 = AtomicI64::new(NO_PRESS);
/// Where the cursor was when it last left the aimed rectangle (the event the hook woke the UI for), packed by [`pack`]:
/// the hook sees a move before `GetCursorPos` reflects it, so the UI that wakes may still read the old place.
static CROSSED: AtomicI64 = AtomicI64::new(NO_PRESS);
/// The event time (`MSLLHOOKSTRUCT::time`, the `GetTickCount` clock) of [`CROSSED`]. Stored first: a read that finds the
/// point of a newer crossing with an older time only counts the age too high.
static CROSSED_AT: AtomicU32 = AtomicU32::new(0);

thread_local! {
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
    /// The hook could not be installed: not tried again until it is not wanted any more.
    static FAILED: Cell<bool> = const { Cell::new(false) };
}

/// Is the hook needed? While the panel is open (it follows the cursor, and so do the bars), a summon is active (the
/// cursor leaving or a click into the game ends it), or a monitor runs a fullscreen app that is not the foreground window
/// (`watching`: the cursor entering or leaving its monitor brings its bars or takes them away). Not while the game has
/// the focus and the panel is closed: gaming does not pay for a hook.
pub fn wanted(panel_open: bool, summoned: bool, watching: bool) -> bool {
    panel_open || summoned || watching
}

/// Is the point `(x, y)` in `r`?
pub fn contains(r: Rect, (x, y): (i32, i32)) -> bool {
    (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y)
}

fn pack(x: i32, y: i32) -> i64 {
    (i64::from(x) << 32) | i64::from(y as u32)
}

fn unpack(v: i64) -> (i32, i32) {
    ((v >> 32) as i32, v as i32)
}

/// What one event of the hook does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Note {
    Nothing,
    /// The cursor left the aimed rectangle (once until the next aim) or a button went down: wake the UI.
    Wake,
}

/// The hook's whole decision for one event at `(x, y)`.
fn note(message: u32, x: i32, y: i32) -> Note {
    match message {
        WM_MOUSEMOVE => {
            let aim = Rect {
                left: AIM[0].load(Ordering::Relaxed),
                top: AIM[1].load(Ordering::Relaxed),
                right: AIM[2].load(Ordering::Relaxed),
                bottom: AIM[3].load(Ordering::Relaxed),
            };
            if contains(aim, (x, y)) || LEFT.swap(true, Ordering::AcqRel) {
                Note::Nothing
            } else {
                Note::Wake
            }
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => {
            PRESS.store(pack(x, y), Ordering::Release);
            Note::Wake
        }
        _ => Note::Nothing,
    }
}

/// The cursor left the aimed rectangle at `(x, y)`, at the event time `time`.
fn record_crossing(x: i32, y: i32, time: u32) {
    CROSSED_AT.store(time, Ordering::Relaxed);
    CROSSED.store(pack(x, y), Ordering::Release);
}

/// The place of the last crossing since the last call, and how many milliseconds ago the hook saw it. Newer than what
/// `GetCursorPos` may still say: the UI takes it for the cursor while it is that fresh (`app::summon`).
pub fn take_crossing() -> Option<((i32, i32), u32)> {
    let v = CROSSED.swap(NO_PRESS, Ordering::AcqRel);
    // SAFETY: a plain call.
    let now = unsafe { GetTickCount() };
    (v != NO_PRESS).then(|| {
        (
            unpack(v),
            now.wrapping_sub(CROSSED_AT.load(Ordering::Relaxed)),
        )
    })
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION {
        // A panic must not unwind into Windows; the event passes either way.
        let _ = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: for `HC_ACTION` Windows passes a pointer to an `MSLLHOOKSTRUCT` valid for this call.
            let ev = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
            let message = wparam.0 as u32;
            if note(message, ev.pt.x, ev.pt.y) == Note::Wake {
                if message == WM_MOUSEMOVE {
                    record_crossing(ev.pt.x, ev.pt.y, ev.time);
                }
                crate::msgs::post_foreground();
            }
        }));
    }
    // SAFETY: forwarding the call this procedure got.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// The hook thread has not been counted yet: the UI waits for its id.
const PENDING: u8 = 0;
/// The hook thread took its place and runs its message loop: the UI owns it (and ends it with `WM_QUIT`).
const RUNNING: u8 = 1;
/// The UI gave up waiting before the thread was running: the thread removes its hook and ends.
const ABANDONED: u8 = 2;

/// The thread's side of the start: it runs only if the UI did not give up before. Exactly one of this and [`abandon`]
/// wins, so a hook is never left installed with nobody to end it.
fn claim(state: &AtomicU8) -> bool {
    state
        .compare_exchange(PENDING, RUNNING, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
}

/// The UI's side after its wait ran out: `true` when the thread had not started running and now never will. `false`: it
/// runs, and the UI keeps it.
fn abandon(state: &AtomicU8) -> bool {
    state
        .compare_exchange(PENDING, ABANDONED, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
}

/// The hook thread: the hook and its message loop. It tells `ready` its id once the hook is installed (`None`: it could
/// not be), and ends on `WM_QUIT`, or at once when the UI gave up on it ([`claim`]).
fn run(ready: mpsc::SyncSender<Option<u32>>, state: Arc<AtomicU8>) {
    // Windows removes, without a word, a hook that does not answer within `LowLevelHooksTimeout`: this thread must get the
    // processor when a game or the UI thread keeps it busy.
    // SAFETY: a plain call on this thread's pseudo handle.
    if let Err(e) = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) }
    {
        log::warn!("launcher: the mouse hook thread keeps its priority: {e}");
    }
    // SAFETY: a plain call; null asks for this process's module.
    let module = unsafe { GetModuleHandleW(None) }.map(HINSTANCE::from).ok();
    // SAFETY: `mouse_proc` is a plain function that never unwinds into Windows.
    let hook = match unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), module, 0) } {
        Ok(h) => h,
        Err(e) => {
            log::warn!("launcher: SetWindowsHookExW(WH_MOUSE_LL) failed: {e}; the bars cannot follow the mouse");
            let _ = ready.send(None);
            return;
        }
    };
    let mut msg = MSG::default();
    // SAFETY: plain calls on this thread; the peek makes its message queue before the id is told, so a quit posted to
    // it is not lost. The id is sent before the claim: the UI that finds the thread running reads it.
    unsafe {
        let _ = PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE);
        let _ = ready.send(Some(GetCurrentThreadId()));
        if claim(&state) {
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {}
        }
        // Failing (Windows took it) is harmless.
        let _ = UnhookWindowsHookEx(hook);
    }
}

/// A running hook thread.
struct Watch {
    thread: u32,
    join: Option<JoinHandle<()>>,
}

impl Watch {
    fn start() -> Option<Self> {
        let (tx, rx) = mpsc::sync_channel(1);
        let state = Arc::new(AtomicU8::new(PENDING));
        let shared = Arc::clone(&state);
        let join = std::thread::Builder::new()
            .name("dbb-summon-mouse".into())
            .spawn(move || run(tx, shared))
            .map_err(|e| log::warn!("launcher: no thread for the mouse hook: {e}"))
            .ok()?;
        let thread = match rx.recv_timeout(Duration::from_millis(READY_MS)) {
            Ok(Some(thread)) => thread,
            Ok(None) => return None,
            Err(_) if abandon(&state) => {
                // Too late to wait: the thread removes its hook and ends when it gets there.
                log::warn!("launcher: the mouse hook thread did not start in {READY_MS} ms");
                return None;
            }
            // The thread took its place just as the wait ran out: it sent its id first, which is there now.
            Err(_) => rx.recv().ok().flatten()?,
        };
        Some(Self {
            thread,
            join: Some(join),
        })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: a plain call with the id of a thread that has a queue; failing (it ended) is harmless.
        let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// Aims the hook at `r` and lets it speak again.
fn aim_at(r: Rect) {
    for (slot, v) in AIM.iter().zip([r.left, r.top, r.right, r.bottom]) {
        slot.store(v, Ordering::Relaxed);
    }
    LEFT.store(false, Ordering::Release);
}

/// Makes the hook match what is wanted: `aim` is the rectangle of the monitor the cursor is on while the hook is wanted
/// ([`wanted`]), `None` when it is not. The hook is installed on the first aim, aimed again on the next ones (a cursor
/// that crossed to another monitor), and removed on `None`. Call it on the UI thread after every reading.
pub fn sync(aim: Option<Rect>) {
    let Some(r) = aim else {
        FAILED.set(false);
        PRESS.store(NO_PRESS, Ordering::Release);
        CROSSED.store(NO_PRESS, Ordering::Release);
        // Dropping it ends the thread, which removes the hook.
        WATCH.with_borrow_mut(|w| *w = None);
        return;
    };
    aim_at(r);
    if WATCH.with_borrow(Option::is_some) || FAILED.get() {
        return;
    }
    match Watch::start() {
        Some(w) => WATCH.with_borrow_mut(|slot| *slot = Some(w)),
        None => FAILED.set(true),
    }
}

/// The hook is installed and working: a summon can rely on it to end.
pub fn active() -> bool {
    WATCH.with_borrow(Option::is_some)
}

/// The hook could not be installed (until it is not wanted any more): nothing would end a hover.
pub fn failed() -> bool {
    FAILED.get()
}

/// The last button press since the last call, where it landed (screen pixels).
pub fn take_press() -> Option<(i32, i32)> {
    let v = PRESS.swap(NO_PRESS, Ordering::AcqRel);
    (v != NO_PRESS).then(|| unpack(v))
}

/// Is the window at the screen point one of ours (a bar, a menu, a popover, the panel)?
pub fn ours_at(x: i32, y: i32) -> bool {
    // SAFETY: a plain call.
    let hwnd: HWND = unsafe { WindowFromPoint(POINT { x, y }) };
    if hwnd.0.is_null() {
        return false;
    }
    let mut pid = 0u32;
    // SAFETY: plain query on a handle that may have gone away.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    // SAFETY: no preconditions.
    pid == unsafe { GetCurrentProcessId() }
}

#[cfg(test)]
mod tests;
