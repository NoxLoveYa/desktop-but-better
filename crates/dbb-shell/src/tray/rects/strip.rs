//! The rectangle of "the taskbar" for the apps that look our window up: the strip a bar reserved on its monitor.
//!
//! An app that opens its menu next to the tray without asking `Shell_NotifyIconGetRect` finds `Shell_TrayWnd` with
//! `FindWindow`, reads its rectangle and compares it with the screen to learn the edge it is on. Our window is that
//! taskbar for it and was 1 x 1 at the origin of the primary monitor, so such a menu went to the corner of the virtual screen
//! (observed 2026-12-06, Logitech G HUB). The window now has the strip of the bar the pointer is on (`dbb_win::tray::rect::
//! strip_of`: what the monitor's work area lost on its top edge to our top bar; a dock's strip at another edge never counts),
//! set when the pointer reaches an icon and again at each click.

use dbb_win::tray::rect::strip_of;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTOPRIMARY,
};

/// The strip the bar of the monitor under `point` reserved; `None`: no strip there (no bar yet) or no monitor.
fn strip_at(
    point: POINT,
    fallback: windows::Win32::Graphics::Gdi::MONITOR_FROM_FLAGS,
) -> Option<(i32, i32, i32, i32)> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: plain calls; `info` is a live local whose `cbSize` is set, as the call requires.
    let ok = unsafe {
        let monitor = MonitorFromPoint(point, fallback);
        !monitor.is_invalid() && GetMonitorInfoW(monitor, &mut info).as_bool()
    };
    let (m, w) = (info.rcMonitor, info.rcWork);
    ok.then(|| {
        strip_of(
            (m.left, m.top, m.right, m.bottom),
            (w.left, w.top, w.right, w.bottom),
        )
    })
    .flatten()
}

/// The pointer is on a bar at `anchor` (a screen point of an icon): the host's window takes that bar's strip. An anchor of
/// `(0, 0)` means "no place" and changes nothing.
pub fn follow(anchor: (i32, i32)) {
    if anchor == (0, 0) {
        return;
    }
    let point = POINT {
        x: anchor.0,
        y: anchor.1,
    };
    if let Some(r) = strip_at(point, MONITOR_DEFAULTTONEAREST) {
        crate::tray::host::set_window_rect(r);
    }
}

/// The host's window exists: until the pointer reaches a bar it has the strip of the primary monitor's.
pub fn follow_primary() {
    if let Some(r) = strip_at(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) {
        crate::tray::host::set_window_rect(r);
    }
}
