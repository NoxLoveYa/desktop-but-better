//! Pointer state read straight from the system.

use windows::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};

/// Cursor position in virtual-desktop physical pixels.
pub fn cursor_pos() -> Option<(i32, i32)> {
    let mut p = POINT::default();
    // SAFETY: `p` is a live local; the call only writes through the pointer.
    unsafe { GetCursorPos(&mut p) }.ok()?;
    Some((p.x, p.y))
}
