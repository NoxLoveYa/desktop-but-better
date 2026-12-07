//! `dbb_trayhook.dll`: one `WH_CALLWNDPROCRET` procedure that `dbb-shell` installs on the thread of explorer's `Shell_TrayWnd`
//! (docs/shell-design.md 6.5, "Icons added to explorer before or around the host"). The system maps the DLL into explorer and
//! calls [`dbb_tray_hook`] after explorer's window procedure handled each message sent to a window of that thread. The
//! procedure copies explorer's tray calls (`WM_COPYDATA`, `dwData` 1, sent to a window of class `Shell_TrayWnd`) and explorer's
//! answer to dbb's hidden observer window and does nothing else. The app that made the call is still blocked in it (its
//! `HICON` is valid) until the procedure returns.
//!
//! **This code runs inside explorer.** A fault here ends explorer, which dbb must never cause, so:
//!
//! * the release profile aborts on a panic, so the procedure has **no panicking path at all**: the lints below deny
//!   `unwrap`, `expect`, indexing, unchecked arithmetic and `panic!`, raw pointers are used only after a null check, the
//!   `windows` crate's `GetClassNameW` (it unwraps) is replaced by a raw import ([`trust`]), and every decision that is not a
//!   Win32 call is in [`filter`] (pure, tested). A test looks for panic strings in the release DLL;
//! * no allocation, no logging, no file or registry access, no parsing: dbb parses the bytes with its own tested parser;
//! * no `DllMain` work of its own, and the one Win32 call that waits (`SendMessageTimeoutW`) is bounded by
//!   [`SEND_TIMEOUT_MS`] and `SMTO_ABORTIFHUNG`; a send that fails or times out stops the hook for [`filter::BREAKER_MS`]
//!   (circuit breaker, for that window only), so a stuck or missing dbb costs explorer's tray thread one short wait per five
//!   seconds, not one per call;
//! * the window it sends to must be of the observer's class **and** belong to a process whose integrity level is at least
//!   explorer's ([`trust`]): a sandboxed process cannot squat on the class and be handed explorer's tray calls.
//!
//! The rlib half of the crate exists only so `dbb-shell` shares the names below with the DLL.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented,
        clippy::string_slice
    )
)]

pub mod filter;
mod trust;

use core::ffi::c_void;
use core::sync::atomic::{AtomicIsize, AtomicU64, Ordering};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, FindWindowExW, SendMessageTimeoutW, CWPRETSTRUCT, HWND_MESSAGE,
    SMTO_ABORTIFHUNG, SMTO_BLOCK, WM_COPYDATA,
};

/// The `dwData` of the `WM_COPYDATA` the hook sends to the observer: a private 64-bit value ("DBBTRAY1"), so the observer
/// takes nothing else for a report. Its `wParam` is [`filter::pack_report`]: the tick the hook read the call at, and explorer's
/// answer to it (`lResult`: non-zero when explorer took it).
pub const OBSERVED_TRAY_CALL: usize = 0x4442_4254_5241_5931;

/// The class of dbb's message-only observer window, which the hook looks up with `FindWindowExW(HWND_MESSAGE, ...)`.
pub const OBSERVER_CLASS: &str = "DesktopButBetter.TrayObserver";

/// The name the hook procedure is exported under (`GetProcAddress`).
pub const HOOK_EXPORT: &str = "dbb_tray_hook";

/// The longest the hook waits for the observer, per call (explorer's tray thread waits that long at most, and after a
/// timeout not again for [`filter::BREAKER_MS`]). Measured round trip of a hooked call (in process, 300 calls): median
/// 0.14 ms, slowest 0.6 ms at normal priority; at idle priority (a starved observer thread) a tail of 20 to 26 ms. 50 ms is
/// above that tail, so a loaded machine does not trip the breaker for nothing, and still 100 times a normal call
/// (docs/shell-design.md 6.5).
pub const SEND_TIMEOUT_MS: u32 = 50;

/// [`OBSERVER_CLASS`] as NUL-terminated UTF-16, made at compile time (a mistake here is a build error, never a runtime one).
const OBSERVER_CLASS_LEN: usize = OBSERVER_CLASS.len() + 1;
static OBSERVER_CLASS_W: [u16; OBSERVER_CLASS_LEN] = ascii_wide(OBSERVER_CLASS);
// The class is read back with `GetClassNameW` into a buffer this long: it must fit, with room to spot a longer name.
const _: () = assert!(OBSERVER_CLASS.len() < filter::CLASS_BUF);

#[allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
const fn ascii_wide<const N: usize>(s: &str) -> [u16; N] {
    // Evaluated by the compiler only: a wrong length or a non-ASCII name stops the build.
    let bytes = s.as_bytes();
    assert!(bytes.len() + 1 == N);
    let mut out = [0u16; N];
    let mut i = 0;
    while i < bytes.len() {
        assert!(bytes[i] < 0x80);
        out[i] = bytes[i] as u16;
        i += 1;
    }
    out
}

/// The observer window, once found and judged (explorer's tray thread is the only caller, so a relaxed cache is enough).
static OBSERVER: AtomicIsize = AtomicIsize::new(0);

/// The tick (`GetTickCount64`) before which nothing is sent: set by a send that failed ([`filter::pause_until`]).
static PAUSED_UNTIL: AtomicU64 = AtomicU64::new(0);

/// The observer window (handle value) whose send failed: the pause holds for that window only ([`filter::breaker_open`]).
static PAUSED_FOR: AtomicIsize = AtomicIsize::new(0);

/// The observer window: the cached one while it exists and is still of the class, else the first window of
/// [`OBSERVER_CLASS`] under `HWND_MESSAGE` whose process is trusted ([`trust::owner_is_trusted`], once per new handle; others
/// are walked past with `hwndChildAfter`, [`filter::MAX_CANDIDATES`] at most). `FindWindowExW` lists the newest window first.
///
/// # Safety
/// Plain Win32 calls with valid arguments.
unsafe fn observer() -> Option<HWND> {
    // SAFETY: plain calls.
    unsafe { find_observer(|h| trust::owner_is_trusted(h)) }
}

/// [`observer`] with the judgment of a candidate's owner given (tests make windows a process cannot be made to own).
///
/// # Safety
/// Plain Win32 calls with valid arguments; `trusted` is called with the handle of a live window of the class.
unsafe fn find_observer(trusted: impl Fn(HWND) -> bool) -> Option<HWND> {
    let cached = OBSERVER.load(Ordering::Relaxed);
    if cached != 0 {
        let h = HWND(cached as *mut c_void);
        // The class check fails for a window that is gone (and for a handle that another kind of window reuses).
        // SAFETY: plain call.
        if unsafe { trust::has_class(h, OBSERVER_CLASS) } {
            return Some(h);
        }
        OBSERVER.store(0, Ordering::Relaxed);
    }
    let mut after = None;
    for _ in 0..filter::MAX_CANDIDATES {
        // SAFETY: the class name is a NUL-terminated static.
        let found = unsafe {
            FindWindowExW(
                Some(HWND_MESSAGE),
                after,
                PCWSTR(OBSERVER_CLASS_W.as_ptr()),
                PCWSTR::null(),
            )
        }
        .ok()?;
        if trusted(found) {
            OBSERVER.store(found.0 as isize, Ordering::Relaxed);
            return Some(found);
        }
        after = Some(found);
    }
    None
}

/// Copies the message and explorer's answer to the observer when it is a tray call. `cwp_ptr`: the `lParam` of the hook call,
/// a `CWPRETSTRUCT`.
///
/// # Safety
/// `cwp_ptr` is the `lParam` the system passed to a `WH_CALLWNDPROCRET` procedure with `nCode >= 0`.
unsafe fn report(cwp_ptr: LPARAM) {
    // SAFETY: for `nCode >= 0` the system passes a valid `CWPRETSTRUCT`; a null pointer is refused first.
    let Some(cwp) = (unsafe { (cwp_ptr.0 as *const CWPRETSTRUCT).as_ref() }) else {
        return;
    };
    if cwp.message != WM_COPYDATA {
        return;
    }
    // The class comes before `lParam` is read as a pointer: only a call to the tray window is known to carry a
    // `COPYDATASTRUCT`; a `WM_COPYDATA` sent inside explorer to any other window could carry anything.
    // SAFETY: plain call.
    if !unsafe { trust::has_class(cwp.hwnd, filter::TRAY_CLASS) } {
        return;
    }
    // SAFETY: for `WM_COPYDATA` to the tray window the `lParam` is the `COPYDATASTRUCT` the system gave this thread's
    // process; null is refused.
    let Some(cds) = (unsafe { (cwp.lParam.0 as *const COPYDATASTRUCT).as_ref() }) else {
        return;
    };
    if !filter::wants_copydata(cds.dwData, cds.cbData, !cds.lpData.is_null()) {
        return;
    }
    // SAFETY: a plain call.
    let now = unsafe { GetTickCount64() };
    // SAFETY: plain calls.
    let Some(observer) = (unsafe { observer() }) else {
        return;
    };
    // The breaker is for the window whose send failed: a lookup that finds another one sends again.
    if filter::breaker_open(
        now,
        PAUSED_UNTIL.load(Ordering::Relaxed),
        PAUSED_FOR.load(Ordering::Relaxed),
        observer.0 as isize,
    ) {
        return;
    }
    let out = COPYDATASTRUCT {
        dwData: OBSERVED_TRAY_CALL,
        cbData: cds.cbData,
        lpData: cds.lpData,
    };
    // SAFETY: `out` and the bytes it names (explorer's copy of the call, valid for this hook call: the sender is still
    // blocked) outlive the call, which returns after the observer ran or after the timeout.
    let sent = unsafe {
        SendMessageTimeoutW(
            observer,
            WM_COPYDATA,
            WPARAM(filter::pack_report(now, cwp.lResult.0 != 0)),
            LPARAM(&out as *const COPYDATASTRUCT as isize),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            SEND_TIMEOUT_MS,
            None,
        )
    };
    if sent.0 == 0 {
        // The observer is hung, gone or too slow: stop sending to this window for a while, so explorer's tray thread never
        // waits more than once per pause.
        // SAFETY: a plain call.
        let failed_at = unsafe { GetTickCount64() };
        PAUSED_FOR.store(observer.0 as isize, Ordering::Relaxed);
        PAUSED_UNTIL.store(filter::pause_until(failed_at), Ordering::Relaxed);
    }
}

/// The `WH_CALLWNDPROCRET` procedure ([`CallWndRetProc`](https://learn.microsoft.com/en-us/windows/win32/winmsg/callwndretproc)).
/// One compare for every message but `WM_COPYDATA`; a tray call is copied to the observer; the next hook always runs.
///
/// # Safety
/// Called by the system as a hook procedure: `lparam` is a `CWPRETSTRUCT` when `code >= 0`.
#[no_mangle]
pub unsafe extern "system" fn dbb_tray_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: `lparam` is the system's `CWPRETSTRUCT` for `code >= 0`.
        unsafe { report(lparam) };
    }
    // SAFETY: a plain call; the hook handle is not needed on current Windows versions.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

#[cfg(test)]
mod tests;
