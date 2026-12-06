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
mod tests {
    use super::*;
    use ::windows::Win32::Foundation::RECT;
    use ::windows::Win32::UI::Shell::{
        ABE_BOTTOM, ABE_TOP, ABM_ACTIVATE, ABM_GETSTATE, ABM_NEW, ABM_REMOVE, ABM_SETSTATE,
        ABM_WINDOWPOSCHANGED,
    };

    fn bar(hwnd: usize, edge: u32, rc: (i32, i32, i32, i32)) -> APPBARDATA {
        APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: HWND(hwnd as *mut c_void),
            uCallbackMessage: 0x8001,
            uEdge: edge,
            rc: RECT {
                left: rc.0,
                top: rc.1,
                right: rc.2,
                bottom: rc.3,
            },
            ..Default::default()
        }
    }

    #[test]
    fn the_wire_message_has_the_words_shell32_sent_for_the_top_bar_of_the_second_monitor() {
        // The layout of a live capture (2026-12-06, Windows 11 26300): `ABM_NEW` (no shared data) and `ABM_SETPOS` (a handle,
        // here 0xc18a) of the top bar at (-2560, 0, 0, 28), the handle valid in process 0x8ef8.
        let d = bar(0x1f50360, ABE_TOP, (-2560, 0, 0, 28));
        assert_eq!(
            wire_message(ABM_NEW, &d, 0, 0x8ef8),
            [0x28, 0x1f50360, 0x8001, 1, 0xfffff600, 0, 0, 28, 0, 0, 0, 0, 0, 0, 0x8ef8, 0]
        );
        assert_eq!(
            wire_message(ABM_SETPOS, &d, 0xc18a, 0x8ef8),
            [0x28, 0x1f50360, 0x8001, 1, 0xfffff600, 0, 0, 28, 0, 0, 3, 0, 0xc18a, 0, 0x8ef8, 0]
        );
    }

    #[test]
    fn a_wide_handle_and_a_negative_lparam_keep_both_halves() {
        let mut d = bar(0x10, ABE_BOTTOM, (0, 0, 0, 0));
        d.lParam = LPARAM(-1);
        let w = wire_message(ABM_QUERYPOS, &d, 0x25c_e939_ab50, 1);
        assert_eq!((w[8], w[9]), (u32::MAX, u32::MAX));
        assert_eq!((w[12], w[13]), (0xe939_ab50, 0x25c));
        assert_eq!(w[10], ABM_QUERYPOS);
    }

    #[test]
    fn only_the_messages_that_answer_in_rc_carry_shared_data() {
        assert!(
            has_shared_data(ABM_QUERYPOS)
                && has_shared_data(ABM_SETPOS)
                && has_shared_data(ABM_GETTASKBARPOS)
        );
        for m in [
            ABM_NEW,
            ABM_REMOVE,
            ABM_ACTIVATE,
            ABM_WINDOWPOSCHANGED,
            ABM_SETSTATE,
            ABM_GETSTATE,
        ] {
            assert!(!has_shared_data(m), "{m}");
        }
    }

    #[test]
    fn the_guards_setstate_carries_the_flags_in_lparam_and_no_shared_handle() {
        // `set_autohide(true)`: ABS_ALWAYSONTOP | ABS_AUTOHIDE = 3 in lParam, the taskbar's window in hWnd, explorer's pid.
        let mut d = bar(0x30a2c, 0, (0, 0, 0, 0));
        d.uCallbackMessage = 0;
        d.lParam = LPARAM(3);
        assert_eq!(
            wire_message(ABM_SETSTATE, &d, 0, 0x8ef8),
            [
                0x28,
                0x30a2c,
                0,
                0,
                0,
                0,
                0,
                0,
                3,
                0,
                ABM_SETSTATE,
                0,
                0,
                0,
                0x8ef8,
                0
            ]
        );
        // `ABM_GETSTATE` carries only the size and the message.
        let g = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            ..Default::default()
        };
        let w = wire_message(ABM_GETSTATE, &g, 0, 0x8ef8);
        assert_eq!(
            (w[0], w[1], w[10], w[12], w[13], w[14]),
            (0x28, 0, ABM_GETSTATE, 0, 0, 0x8ef8)
        );
    }
}
