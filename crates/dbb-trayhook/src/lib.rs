//! `dbb_trayhook.dll`: one `WH_CALLWNDPROC` procedure that `dbb-shell` installs on the thread of explorer's `Shell_TrayWnd`
//! (docs/shell-design.md 6.5, "Icons added to explorer before or around the host"). The system maps the DLL into explorer and
//! calls [`dbb_tray_hook`] before explorer's window procedure handles each message sent to a window of that thread. The
//! procedure copies explorer's tray calls (`WM_COPYDATA`, `dwData` 1, sent to a window of class `Shell_TrayWnd`) to dbb's
//! hidden observer window and does nothing else.
//!
//! **This code runs inside explorer.** A fault here ends explorer, which dbb must never cause, so:
//!
//! * the release profile aborts on a panic, so the procedure has **no panicking path at all**: the lints below deny
//!   `unwrap`, `expect`, indexing, unchecked arithmetic and `panic!`, raw pointers are used only after a null check, and
//!   every decision that is not a Win32 call is in [`filter`] (pure, tested);
//! * no allocation, no logging, no file or registry access, no parsing: dbb parses the bytes with its own tested parser;
//! * no `DllMain` work of its own, and the one Win32 call that waits (`SendMessageTimeoutW`) is bounded by
//!   [`SEND_TIMEOUT_MS`] and `SMTO_ABORTIFHUNG`, so a stuck or missing dbb costs explorer's tray thread 100 ms at most per
//!   call, and a call at once when dbb is hung.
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

use core::ffi::c_void;
use core::sync::atomic::{AtomicIsize, Ordering};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, FindWindowExW, GetClassNameW, IsWindow, SendMessageTimeoutW, CWPSTRUCT,
    HWND_MESSAGE, SMTO_ABORTIFHUNG, SMTO_BLOCK, WM_COPYDATA,
};

/// The `dwData` of the `WM_COPYDATA` the hook sends to the observer: a private 64-bit value ("DBBTRAY1"), so the observer
/// takes nothing else for a report.
pub const OBSERVED_TRAY_CALL: usize = 0x4442_4254_5241_5931;

/// The class of dbb's message-only observer window, which the hook looks up with `FindWindowExW(HWND_MESSAGE, ...)`.
pub const OBSERVER_CLASS: &str = "DesktopButBetter.TrayObserver";

/// The name the hook procedure is exported under (`GetProcAddress`).
pub const HOOK_EXPORT: &str = "dbb_tray_hook";

/// The longest the hook waits for the observer, per call (explorer's tray thread waits that long at most).
pub const SEND_TIMEOUT_MS: u32 = 100;

/// [`OBSERVER_CLASS`] as NUL-terminated UTF-16, made at compile time (a mistake here is a build error, never a runtime one).
const OBSERVER_CLASS_LEN: usize = OBSERVER_CLASS.len() + 1;
static OBSERVER_CLASS_W: [u16; OBSERVER_CLASS_LEN] = ascii_wide(OBSERVER_CLASS);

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

/// The observer window, once found (explorer's tray thread is the only caller, so a relaxed cache is enough).
static OBSERVER: AtomicIsize = AtomicIsize::new(0);

/// The observer window: the cached one while it exists, else the one of [`OBSERVER_CLASS`] under `HWND_MESSAGE`.
///
/// # Safety
/// Plain Win32 calls with valid arguments.
unsafe fn observer() -> Option<HWND> {
    let cached = OBSERVER.load(Ordering::Relaxed);
    if cached != 0 {
        let h = HWND(cached as *mut c_void);
        // SAFETY: `IsWindow` accepts any handle value.
        if unsafe { IsWindow(Some(h)) }.as_bool() {
            return Some(h);
        }
    }
    // SAFETY: the class name is a NUL-terminated static.
    let found = unsafe {
        FindWindowExW(
            Some(HWND_MESSAGE),
            None,
            PCWSTR(OBSERVER_CLASS_W.as_ptr()),
            PCWSTR::null(),
        )
    }
    .ok()?;
    OBSERVER.store(found.0 as isize, Ordering::Relaxed);
    Some(found)
}

/// Copies the message to the observer when it is a tray call. `cwp_ptr`: the `lParam` of the hook call, a `CWPSTRUCT`.
///
/// # Safety
/// `cwp_ptr` is the `lParam` the system passed to a `WH_CALLWNDPROC` procedure with `nCode >= 0`.
unsafe fn report(cwp_ptr: LPARAM) {
    // SAFETY: for `nCode >= 0` the system passes a valid `CWPSTRUCT`; a null pointer is refused first.
    let Some(cwp) = (unsafe { (cwp_ptr.0 as *const CWPSTRUCT).as_ref() }) else {
        return;
    };
    if cwp.message != WM_COPYDATA {
        return;
    }
    // SAFETY: for `WM_COPYDATA` the `lParam` is the `COPYDATASTRUCT` the system gave this thread's process; null is refused.
    let Some(cds) = (unsafe { (cwp.lParam.0 as *const COPYDATASTRUCT).as_ref() }) else {
        return;
    };
    if !filter::wants_copydata(cds.dwData, cds.cbData, !cds.lpData.is_null()) {
        return;
    }
    let mut class = [0u16; filter::CLASS_BUF];
    // SAFETY: `class` is a live buffer of the length it is told.
    let len = unsafe { GetClassNameW(cwp.hwnd, &mut class) };
    if !filter::is_tray_class(&class, len) {
        return;
    }
    // SAFETY: plain calls.
    let Some(observer) = (unsafe { observer() }) else {
        return;
    };
    let out = COPYDATASTRUCT {
        dwData: OBSERVED_TRAY_CALL,
        cbData: cds.cbData,
        lpData: cds.lpData,
    };
    // SAFETY: `out` and the bytes it names (explorer's copy of the call, valid for this hook call) outlive the call, which
    // returns after the observer ran or after the timeout. Nothing else is done with the result.
    let _ = unsafe {
        SendMessageTimeoutW(
            observer,
            WM_COPYDATA,
            WPARAM(cwp.hwnd.0 as usize),
            LPARAM(&out as *const COPYDATASTRUCT as isize),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            SEND_TIMEOUT_MS,
            None,
        )
    };
}

/// The `WH_CALLWNDPROC` procedure ([`CallWndProc`](https://learn.microsoft.com/en-us/windows/win32/winmsg/callwndproc)).
/// One compare for every message but `WM_COPYDATA`; a tray call is copied to the observer; the next hook always runs.
///
/// # Safety
/// Called by the system as a hook procedure: `lparam` is a `CWPSTRUCT` when `code >= 0`.
#[no_mangle]
pub unsafe extern "system" fn dbb_tray_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: `lparam` is the system's `CWPSTRUCT` for `code >= 0`.
        unsafe { report(lparam) };
    }
    // SAFETY: a plain call; the hook handle is not needed on current Windows versions.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

#[cfg(test)]
mod tests;
