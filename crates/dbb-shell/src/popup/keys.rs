//! The keyboard state a popup's content reads while it handles an event.

use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_SHIFT};

/// Shift is down. GetKeyState: the state as of the message being handled (the popup's thread), which is what a Tab or a
/// click in the event handler means; one reader for the Alt+Tab overlay, the window list and the media popover.
pub fn shift_down() -> bool {
    // SAFETY: a plain call.
    let state = unsafe { GetKeyState(i32::from(VK_SHIFT.0)) };
    state < 0
}
