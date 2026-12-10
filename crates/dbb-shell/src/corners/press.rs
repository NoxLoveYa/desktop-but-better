//! The hand-over of a press on a corner pixel (`docs/dock-extras.md` 6.3, decision D4). The corner window is topmost on
//! its pixel, so it takes every button message there. When a bar of ours has input at that pixel (the top bar's Windows
//! glyph or notification icon, the dock's input window, an auto-hiding dock's trigger window) the message goes on to that
//! window, as if the corner window were not there. Where no bar of ours is, the press is lost.
//!
//! The window to hand it to is found by walking the z-order below the corner window: the first visible window that is not
//! click-through and whose shape holds the pixel decides, and it must be one of ours.

use windows::Win32::{
    Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
    Graphics::Gdi::{CreateRectRgn, DeleteObject, GetWindowRgn, PtInRegion, ScreenToClient},
    UI::WindowsAndMessaging::{
        GetWindow, GetWindowLongPtrW, GetWindowRect, IsWindowVisible, PostMessageW, GWL_EXSTYLE,
        GW_HWNDNEXT, WS_EX_TRANSPARENT,
    },
};

use super::Press;

/// The class of a bar's input window (`glass_window::native`).
const CLASS_INPUT: &str = "DesktopButBetter.Input";
/// The class of an auto-hiding dock's trigger window (`dock::trigger`).
const CLASS_TRIGGER: &str = "DesktopButBetter.DockTrigger";

/// Whether a window of this class takes the press of a corner: the bars' two kinds of mouse windows.
fn takes_press(class: &str) -> bool {
    class == CLASS_INPUT || class == CLASS_TRIGGER
}

/// The `lParam` of a button message at client point `p`: x in the low word, y in the high word (as Windows packs it).
fn client_lparam(p: POINT) -> isize {
    ((u32::from(p.y as u16) << 16) | u32::from(p.x as u16)) as isize
}

/// Hands `press` (taken by the corner window `corner`) to the bar window under it. `false`: no bar of ours has input at
/// that pixel, or the post was refused; the press is lost then.
pub(crate) fn hand_over(corner: isize, press: &Press) -> bool {
    let at = press.point;
    let Some(target) = window_below(HWND(corner as *mut _), at) else {
        return false;
    };
    if !takes_press(&dbb_win::backdrop::windows_set::class_name(
        target.0 as isize,
    )) {
        return false;
    }
    let mut client = at;
    // SAFETY: plain calls with a handle by value and a live local; a window that is gone fails them.
    unsafe {
        if !ScreenToClient(target, &mut client).as_bool() {
            return false;
        }
        PostMessageW(
            Some(target),
            press.msg,
            WPARAM(usize::from(press.keys)),
            LPARAM(client_lparam(client)),
        )
        .is_ok()
    }
}

/// The first window below `corner` in the z-order that has input at the screen point `at`.
fn window_below(corner: HWND, at: POINT) -> Option<HWND> {
    let mut current = corner;
    // SAFETY: plain calls with handles by value; a window that goes meanwhile makes them fail, which ends the walk.
    unsafe {
        while let Ok(next) = GetWindow(current, GW_HWNDNEXT) {
            current = next;
            if has_input_at(current, at) {
                return Some(current);
            }
        }
    }
    None
}

/// Whether `window` is visible, not click-through, and its rectangle and region hold the screen point `at`.
///
/// # Safety
/// `window` is a handle by value; a stale one only makes the calls fail.
unsafe fn has_input_at(window: HWND, at: POINT) -> bool {
    if !IsWindowVisible(window).as_bool() {
        return false;
    }
    if GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT.0 != 0 {
        return false;
    }
    let mut rect = RECT::default();
    if GetWindowRect(window, &mut rect).is_err()
        || at.x < rect.left
        || at.x >= rect.right
        || at.y < rect.top
        || at.y >= rect.bottom
    {
        return false;
    }
    // A window region (the input window's glass shape) narrows the rectangle; `0` is "no region".
    let region = CreateRectRgn(0, 0, 0, 0);
    let inside = GetWindowRgn(window, region).0 == 0
        || PtInRegion(region, at.x - rect.left, at.y - rect.top).as_bool();
    let _ = DeleteObject(region.into());
    inside
}

#[cfg(test)]
mod tests;
