//! A message pump for the main thread: TSF calls and out-of-context hooks need one.

use std::time::{Duration, Instant};

use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MsgWaitForMultipleObjects, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    QS_ALLINPUT, WM_QUIT,
};

/// Handles the messages that are waiting. `false` when `WM_QUIT` came.
pub fn drain() -> bool {
    let mut msg = MSG::default();
    // SAFETY: `msg` outlives each call.
    while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
        if msg.message == WM_QUIT {
            return false;
        }
        // SAFETY: a message just taken from our queue.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    true
}

/// Waits `ms` milliseconds and handles messages meanwhile.
pub fn pump_for(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() || !drain() {
            return;
        }
        // SAFETY: no handles; wakes on any queued message or the timeout.
        unsafe { MsgWaitForMultipleObjects(None, false, left.as_millis() as u32, QS_ALLINPUT) };
    }
}

/// Runs until `WM_QUIT`.
pub fn run_until_quit() {
    while drain() {
        // SAFETY: no handles; wakes on any queued message.
        unsafe { MsgWaitForMultipleObjects(None, false, u32::MAX, QS_ALLINPUT) };
    }
}
