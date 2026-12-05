//! Small Win32 helpers of the stage thread: repaint, pump, sleep while pumping, a counter and a move.

use super::*;

pub(super) fn repaint(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
        let _ = UpdateWindow(hwnd);
    }
}

/// Handles pending paint messages so the window stays responsive during a script.
pub(super) fn pump() {
    let mut msg = MSG::default();
    while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
        if msg.message == WM_COMMAND_READY {
            // A command posted while a script runs: leave it for the loop (re-post it).
            let _ = unsafe { PostMessageW(None, WM_COMMAND_READY, WPARAM(0), LPARAM(0)) };
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

pub(super) fn sleep_pumping(d: Duration) {
    thread::sleep(d);
    pump();
}

pub(super) fn set_counter(hwnd: HWND, counter: u32) {
    PAINT.with(|p| p.borrow_mut().content = Content::Stripe((counter as usize % PALETTE_LEN) as u8));
    repaint(hwnd);
}

/// Changes the colour of the rows `top..bottom` and repaints only those.
pub(super) fn set_rows(hwnd: HWND, top: i32, bottom: i32, index: u8) {
    PAINT.with(|p| p.borrow_mut().content = Content::Rows { top, bottom, index });
    let mut client = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut client) };
    let rows = RECT { top, bottom, ..client };
    unsafe {
        let _ = InvalidateRect(Some(hwnd), Some(&rows), false);
        let _ = UpdateWindow(hwnd);
    }
}

pub(super) fn move_to(hwnd: HWND, x: i32, y: i32) {
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            None,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
}
