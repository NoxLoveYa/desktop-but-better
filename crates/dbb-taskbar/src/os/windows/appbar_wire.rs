//! The app bar message as it travels to explorer's `Shell_TrayWnd`, and a bounded send of it.
//!
//! `SHAppBarMessage` looks the taskbar up with `FindWindow("Shell_TrayWnd")` and sends with a plain `SendMessage`. While
//! our shell hosts the tray, that window is ours, and a stalled host would stall the caller (the guard's
//! `ABM_SETSTATE`/`GETSTATE`, the shell's own bars). Callers that must not block send the same words straight to
//! explorer's window with a timeout instead (docs/shell-design.md 4, 6.5).

use super::wnd;
use ::windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use ::windows::Win32::System::DataExchange::COPYDATASTRUCT;
use ::windows::Win32::UI::Shell::{ABM_GETTASKBARPOS, ABM_QUERYPOS, ABM_SETPOS, APPBARDATA};
use ::windows::Win32::UI::WindowsAndMessaging::{
    SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_COPYDATA,
};
use std::ffi::c_void;
use std::mem::size_of;

/// Bytes of the `APPBARDATA` as it travels (and of the shared copy).
pub const WIRE_ABD_SIZE: usize = 40;

/// How long a send waits for explorer (`SHAppBarMessage` waits without limit).
pub const SEND_TIMEOUT_MS: u32 = 2000;

/// The app bar message as `shell32` sends it in `WM_COPYDATA` (`dwData` 0, 64 bytes, read off live calls on Windows 11
/// 26100/26300): the 40 bytes of the caller's `APPBARDATA` (32-bit `HWND`, 64-bit `lParam`), `dwMessage`, the handle of the
/// shared copy of the data (0 when the message has none) and the process that handle is valid in.
pub fn wire_message(message: u32, d: &APPBARDATA, shared: u64, process: u32) -> [u32; 16] {
    let lp = d.lParam.0 as i64 as u64;
    [
        WIRE_ABD_SIZE as u32,
        d.hWnd.0 as usize as u32,
        d.uCallbackMessage,
        d.uEdge,
        d.rc.left as u32,
        d.rc.top as u32,
        d.rc.right as u32,
        d.rc.bottom as u32,
        lp as u32,
        (lp >> 32) as u32,
        message,
        0,
        shared as u32,
        (shared >> 32) as u32,
        process,
        0,
    ]
}

/// The messages whose data goes through shared memory (explorer answers in `rc`).
pub fn has_shared_data(message: u32) -> bool {
    matches!(message, ABM_QUERYPOS | ABM_SETPOS | ABM_GETTASKBARPOS)
}

/// Bytes of the whole message ([`wire_message`]), and of its `WM_COPYDATA` with `dwData` 0.
pub const WIRE_SIZE: usize = 64;

/// The fields of a call that reached us as `WM_COPYDATA` (`dwData` 0): the layout of [`wire_message`] read back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WireCall {
    /// The `APPBARDATA.hWnd` of the caller (32 bits, as it travels).
    pub hwnd: u32,
    pub message: u32,
    /// The handle of the shared copy of the data, valid in [`process`](Self::process); 0: none.
    pub shared: u64,
    /// The process the handle is valid in (what `SHLockShared` is given with it).
    pub process: u32,
}

/// Reads `bytes` as an app bar call. `None` unless it has exactly the size and the `cbSize` of the layout we know: any other
/// shape is left to explorer.
pub fn parse_wire(bytes: &[u8]) -> Option<WireCall> {
    if bytes.len() != WIRE_SIZE {
        return None;
    }
    let word = |i: usize| {
        u32::from_le_bytes([
            bytes[4 * i],
            bytes[4 * i + 1],
            bytes[4 * i + 2],
            bytes[4 * i + 3],
        ])
    };
    if word(0) as usize != WIRE_ABD_SIZE {
        return None;
    }
    Some(WireCall {
        hwnd: word(1),
        message: word(10),
        shared: u64::from(word(12)) | u64::from(word(13)) << 32,
        process: word(14),
    })
}

/// Words of the shared copy of an `APPBARDATA` (40 bytes: [`WIRE_ABD_SIZE`]): the edge and the rectangle.
const WORD_EDGE: usize = 3;
const WORD_RC: usize = 4;

/// What `ABM_GETTASKBARPOS` writes into the caller's shared copy: the edge (`uEdge`, word 3) and the rectangle (`rc`, words
/// 4 to 7), every other word kept. `block` is the 40 bytes of the copy as words.
pub fn answer_taskbar_pos(
    block: &mut [u32; WIRE_ABD_SIZE / 4],
    edge: u32,
    rc: (i32, i32, i32, i32),
) {
    block[WORD_EDGE] = edge;
    block[WORD_RC] = rc.0 as u32;
    block[WORD_RC + 1] = rc.1 as u32;
    block[WORD_RC + 2] = rc.2 as u32;
    block[WORD_RC + 3] = rc.3 as u32;
}

/// `WM_COPYDATA` of `msg` to `explorer` with `SMTO_ABORTIFHUNG` and `timeout_ms`. `None` when the send failed (timeout,
/// hung or gone window); otherwise explorer's answer.
pub fn send(explorer: isize, wparam: usize, msg: &[u32; 16], timeout_ms: u32) -> Option<usize> {
    let cds = COPYDATASTRUCT {
        dwData: 0,
        cbData: size_of::<[u32; 16]>() as u32,
        lpData: msg.as_ptr() as *mut c_void,
    };
    let mut result = 0usize;
    // SAFETY: `cds` and `msg` outlive the synchronous call; the system copies them for explorer.
    let sent = unsafe {
        SendMessageTimeoutW(
            HWND(explorer as *mut c_void),
            WM_COPYDATA,
            WPARAM(wparam),
            LPARAM(&cds as *const COPYDATASTRUCT as isize),
            SMTO_ABORTIFHUNG,
            timeout_ms,
            Some(&mut result),
        )
    };
    (sent.0 != 0).then_some(result)
}

/// A message without shared data (`ABM_SETSTATE`, `ABM_GETSTATE`, ...) straight to `explorer`'s own taskbar window (the
/// caller looked it up with [`wnd::explorer_primary_taskbar`]; with none there is no answer, never `SHAppBarMessage`),
/// bounded by [`SEND_TIMEOUT_MS`]. `None` when the send failed (timeout, hung or gone window): that is "no answer", never
/// a `0` that a caller could read as a state.
pub fn call_without_data(explorer: isize, message: u32, d: &APPBARDATA) -> Option<usize> {
    debug_assert!(!has_shared_data(message));
    let pid = wnd::pid_tid(explorer).0;
    let msg = wire_message(message, d, 0, pid);
    send(explorer, d.hWnd.0 as usize, &msg, SEND_TIMEOUT_MS)
}

#[cfg(test)]
mod tests;
