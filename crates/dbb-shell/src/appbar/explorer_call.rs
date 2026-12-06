//! The one explorer call of the app bar module: the message sent to explorer's own window with a timeout, `SHAppBarMessage` as the fallback.

use std::sync::atomic::{AtomicU32, Ordering};

use dbb_taskbar::os::windows::appbar_wire::{has_shared_data, send, wire_message, WIRE_ABD_SIZE};
use windows::Win32::{
    Foundation::{HANDLE, RECT},
    UI::Shell::{
        SHAllocShared, SHAppBarMessage, SHFreeShared, SHLockShared, SHUnlockShared, APPBARDATA,
    },
};

use super::{cached_explorer_id, ExplorerId, CALL_TIMEOUT_MS};

/// Calls that timed out while explorer might still hold their shared block (left alone on purpose).
static LEAKED_BLOCKS: AtomicU32 = AtomicU32::new(0);

/// The answer `ABM_QUERYPOS`/`SETPOS` wrote back into the first 40 bytes of the shared block, or `None` when the block could
/// not be locked (`words` null).
pub(super) fn rc_from_words(words: Option<&[u32]>) -> Option<RECT> {
    let w = words?;
    Some(RECT {
        left: w[4] as i32,
        top: w[5] as i32,
        right: w[6] as i32,
        bottom: w[7] as i32,
    })
}

/// Where a call goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    /// The message is sent to explorer's own window, bounded by [`CALL_TIMEOUT_MS`].
    Direct(ExplorerId),
    /// `SHAppBarMessage`: explorer has no window we know and no host of ours can be the one `FindWindow` finds.
    Shell,
    /// No call: explorer has no window, and `SHAppBarMessage` would find the tray host's own.
    None,
}

/// The route of a call: direct whenever explorer's window is known; `SHAppBarMessage` only as the fallback when it is not,
/// and never while the tray host runs (it would find the host's window).
pub(super) fn route(explorer: Option<ExplorerId>, host_runs: bool) -> Route {
    match explorer {
        Some(id) => Route::Direct(id),
        None if host_runs => Route::None,
        None => Route::Shell,
    }
}

/// The message sent to explorer's own window with a timeout (see the module docs), `SHAppBarMessage` only when explorer has no
/// window we know. `0` when explorer has no window, did not answer, or (messages with shared data) the answer could not be
/// read back.
pub fn call(message: u32, d: &mut APPBARDATA) -> usize {
    let (explorer, pid) = match route(cached_explorer_id(), crate::tray::direct_app_bars()) {
        Route::Direct(id) => (id.hwnd, id.pid),
        Route::Shell => {
            // SAFETY: `d` is a live local with `cbSize` and `hWnd` set, as the callers make it.
            return unsafe { SHAppBarMessage(message, d) };
        }
        Route::None => return 0,
    };
    let mut shared = HANDLE::default();
    if has_shared_data(message) {
        // A block made for our own process is not a handle in explorer's: `find_explorer_tray(0)` must not return our window.
        // SAFETY: no arguments.
        debug_assert!(pid != unsafe { windows::Win32::System::Threading::GetCurrentProcessId() });
        let abd = wire_message(message, d, 0, 0);
        // SAFETY: the first 40 bytes of `abd` are the data to copy; the block is made for explorer's process.
        shared = unsafe { SHAllocShared(Some(abd.as_ptr().cast()), WIRE_ABD_SIZE as u32, pid) };
        if shared.is_invalid() {
            return 0;
        }
    }
    let msg = wire_message(message, d, shared.0 as usize as u64, pid);
    let Some(result) = send(explorer, d.hWnd.0 as usize, &msg, CALL_TIMEOUT_MS) else {
        if !shared.is_invalid() {
            // Explorer may still use the block: it is left alone (a leaked page in explorer beats a write into freed memory).
            let n = LEAKED_BLOCKS.fetch_add(1, Ordering::Relaxed) + 1;
            log::debug!("app bar call {message} timed out: its shared block is left to explorer ({n} so far)");
        }
        return 0;
    };
    if shared.is_invalid() {
        return result;
    }
    // SAFETY: the block is the one made above; explorer has finished with it (the call returned).
    let rc = unsafe {
        let p = SHLockShared(shared, pid);
        let rc = if p.is_null() {
            rc_from_words(None)
        } else {
            let rc = rc_from_words(Some(std::slice::from_raw_parts(
                p as *const u32,
                WIRE_ABD_SIZE / 4,
            )));
            let _ = SHUnlockShared(p);
            rc
        };
        let _ = SHFreeShared(shared, pid);
        rc
    };
    match rc {
        Some(rc) => {
            d.rc = rc;
            result
        }
        None => {
            log::warn!("app bar call {message}: the shared answer could not be read back");
            0
        }
    }
}
