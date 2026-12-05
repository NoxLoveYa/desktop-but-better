//! Win32 helpers of the harness that the library does not (and should not) have: forcing the
//! foreground, injecting a click, pumping messages, a few window styles. Everything the product
//! needs (DPI, monitors, clocks, cloaking, the cursor, the window under a point) is in `dbb-win`;
//! the few of those the tests use all the time are re-exported here so they name one module.

use std::ffi::c_void;

pub use dbb_win::{
    clock::{dwm_flush, qpc_100ns},
    input::cursor_pos,
    monitor::{monitor_at, MonitorInfo},
    window::window_from_point as window_at,
};
use dbb_win::window::{hide, show, HideMethod};
use windows::Win32::{
    Foundation::HWND,
    Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFO},
    System::Threading::{AttachThreadInput, GetCurrentThreadId},
    UI::{
        Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
            MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE,
            MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT, VK_F24,
        },
        WindowsAndMessaging::{
            BringWindowToTop, DispatchMessageW, GetForegroundWindow, GetSystemMetrics,
            GetWindowLongPtrW, GetWindowThreadProcessId, MsgWaitForMultipleObjects, PeekMessageW,
            SetCursorPos, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, SwitchToThisWindow,
            TranslateMessage, GWL_EXSTYLE, HWND_TOPMOST, MSG, PM_REMOVE, QS_ALLINPUT,
            SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        },
    },
};

/// The window handle of an integer (`HWND` as `isize`).
pub fn hwnd_from_value(value: isize) -> HWND {
    HWND(value as *mut c_void)
}

/// DWMWA_CLOAK on or off: DWM stops composing the window; no window state change, no animation.
pub fn set_cloak(hwnd: HWND, cloaked: bool) -> Result<(), String> {
    if cloaked {
        hide(hwnd, HideMethod::Cloak)
    } else {
        show(hwnd, HideMethod::Cloak)
    }
}

/// The window that has the keyboard focus, as an integer (0 when none).
pub fn foreground() -> isize {
    unsafe { GetForegroundWindow() }.0 as isize
}

/// Makes `hwnd` the foreground window although this process is not in the foreground (a test stands
/// in for a game being started). The foreground lock refuses a plain `SetForegroundWindow`, so, in
/// this order: (1) the calling thread attaches its input queue to the foreground thread's for the
/// call; (2) an input event is injected (a press and release of F24, a key nothing uses: "the
/// process that received the last input event" may take the foreground), then the call is
/// repeated; (3) `SwitchToThisWindow`. True when `hwnd` is the foreground window afterwards.
pub fn force_foreground(hwnd: HWND) -> bool {
    let is_foreground = || {
        for _ in 0..10 {
            if unsafe { GetForegroundWindow() } == hwnd {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        false
    };
    let me = unsafe { GetCurrentThreadId() };
    let fg = unsafe { GetForegroundWindow() };
    let fg_thread = if fg.0.is_null() {
        0
    } else {
        unsafe { GetWindowThreadProcessId(fg, None) }
    };
    let attached = fg_thread != 0
        && fg_thread != me
        && unsafe { AttachThreadInput(me, fg_thread, true) }.as_bool();
    let _ = unsafe { BringWindowToTop(hwnd) };
    let _ = unsafe { SetForegroundWindow(hwnd) };
    if attached {
        let _ = unsafe { AttachThreadInput(me, fg_thread, false) };
    }
    if is_foreground() {
        return true;
    }
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_F24,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let inputs = [key(Default::default()), key(KEYEVENTF_KEYUP)];
    let _ = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    let _ = unsafe { SetForegroundWindow(hwnd) };
    if is_foreground() {
        return true;
    }
    unsafe { SwitchToThisWindow(hwnd, true) };
    is_foreground()
}

/// Adds extended window styles (never activated, no taskbar button).
pub fn add_ex_style(hwnd: HWND, bits: u32) {
    let current = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    unsafe { SetWindowLongPtrW(hwnd, GWL_EXSTYLE, current | bits as isize) };
}

/// Puts the window on top of every other topmost window, without activating it.
pub fn raise_topmost(hwnd: HWND) {
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    };
}

/// The work area of `monitor` (the monitor without the taskbar) as `(left, top, right, bottom)`.
pub fn work_area_of(monitor: &MonitorInfo) -> Option<(i32, i32, i32, i32)> {
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: `info` is a live local with `cbSize` set; a stale handle makes the call fail.
    unsafe { GetMonitorInfoW(HMONITOR(monitor.handle as *mut c_void), &mut info) }.as_bool().then_some(())?;
    let r = info.rcWork;
    Some((r.left, r.top, r.right, r.bottom))
}

/// Moves the cursor (tests that put it back where it was).
pub fn set_cursor_pos(x: i32, y: i32) {
    let _ = unsafe { SetCursorPos(x, y) };
}

/// Dispatches this thread's pending messages.
pub fn pump_messages() {
    let mut msg = MSG::default();
    while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Waits up to `timeout_ms` for a message to arrive on this thread (no busy loop).
pub fn wait_for_message(timeout_ms: u32) {
    unsafe {
        MsgWaitForMultipleObjects(None, false, timeout_ms, QS_ALLINPUT);
    }
}

/// One left click at the virtual-desktop point `(x, y)`, injected like a real mouse in ONE
/// `SendInput` call (an absolute move, press and release), so a hand moving the real mouse at
/// the same time cannot take the cursor off the point between the move and the click.
pub fn click_at(x: i32, y: i32) -> bool {
    let (vx, vy) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
        )
    };
    let (vw, vh) = unsafe {
        (
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    let (nx, ny) = absolute_coords(x - vx, y - vy, vw, vh);
    let input = |dx, dy, flags| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let inputs = [
        input(
            nx,
            ny,
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        ),
        input(0, 0, MOUSEEVENTF_LEFTDOWN),
        input(0, 0, MOUSEEVENTF_LEFTUP),
    ];
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    sent == inputs.len() as u32
}

/// Maps a pixel of a `w` x `h` virtual desktop (origin at the desktop's top-left) to the
/// 0..=65535 coordinates of an absolute mouse move, rounding to the pixel's centre.
pub fn absolute_coords(x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
    let map = |v: i32, size: i32| (((i64::from(v) * 2 + 1) * 65536) / (i64::from(size.max(1)) * 2)) as i32;
    (map(x, w), map(y, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_mouse_coordinates_hit_the_pixel_centre() {
        // A 2560x1440 desktop: pixel 0 is at 12.8 of 65536, the last column at 65523.2 and
        // the last row at 65513.4 (rounded down).
        let (x0, _) = absolute_coords(0, 0, 2560, 1440);
        let (x_last, y_last) = absolute_coords(2559, 1439, 2560, 1440);
        assert_eq!(x0, 12);
        assert_eq!((x_last, y_last), (65523, 65513));
        // The system maps it back to the same pixel: x * size / 65536 floors to the pixel.
        for x in [0, 1, 1280, 2559] {
            let (nx, _) = absolute_coords(x, 0, 2560, 1440);
            assert_eq!((i64::from(nx) * 2560 / 65536) as i32, x);
        }
        // A desktop that starts left of the primary monitor: coordinates are relative to it.
        let (nx, _) = absolute_coords(2560, 0, 5120, 1440);
        assert_eq!((i64::from(nx) * 5120 / 65536) as i32, 2560);
    }
}
