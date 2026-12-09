//! The monitor a popup opens on: its work area and its scale.

use dbb_win::backdrop::Rect;
use windows::Win32::{
    Foundation::POINT,
    Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
        MONITOR_DEFAULTTONULL,
    },
    UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
};

use super::place::Anchor;

/// A point inside the anchor: its centre (an item) or the point itself.
pub fn anchor_point(anchor: Anchor) -> (i32, i32) {
    match anchor {
        Anchor::Above(r) | Anchor::Below(r) | Anchor::BelowCentred(r) => {
            ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
        }
        Anchor::Point { x, y } => (x, y),
    }
}

/// The work area (the monitor without the strips app bars reserve) of the monitor nearest to `(x, y)`, and its
/// effective DPI (96 = 100 %). `None` when Windows does not know the monitor.
pub fn work_area_at(x: i32, y: i32) -> Option<(Rect, u32)> {
    // SAFETY: plain calls with values and a live local; the system owns the handle.
    unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let (mut dx, mut dy) = (0u32, 0u32);
        let dpi =
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() && dx > 0 {
                dx
            } else {
                96
            };
        let w = info.rcWork;
        Some((
            Rect {
                left: w.left,
                top: w.top,
                right: w.right,
                bottom: w.bottom,
            },
            dpi,
        ))
    }
}

/// The monitor nearest to `(x, y)`, as the integer a `MonitorDesc::handle` is. `None` when Windows knows none.
pub fn monitor_at(x: i32, y: i32) -> Option<isize> {
    // SAFETY: a plain call with values; the system owns the handle.
    let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    (!monitor.is_invalid()).then_some(monitor.0 as isize)
}

/// The whole rectangle (not the work area) of the monitor nearest to `(x, y)`. `None` when Windows does not know the
/// monitor.
pub fn monitor_rect_at(x: i32, y: i32) -> Option<Rect> {
    // SAFETY: plain calls with values and a live local; the system owns the handle.
    unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let r = info.rcMonitor;
        Some(Rect {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        })
    }
}

/// The device name (`\\.\DISPLAY1`, as `monitors` lists it) of the monitor that contains `(x, y)`. `None` when no monitor
/// does (the one it was on was removed).
pub fn device_at(x: i32, y: i32) -> Option<String> {
    let mut info = MONITORINFOEXW {
        monitorInfo: MONITORINFO {
            cbSize: size_of::<MONITORINFOEXW>() as u32,
            ..Default::default()
        },
        szDevice: [0; 32],
    };
    // SAFETY: plain calls with values and a live local whose first field is the `MONITORINFO` the call fills.
    unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL);
        if !GetMonitorInfoW(
            monitor,
            &mut info as *mut MONITORINFOEXW as *mut MONITORINFO,
        )
        .as_bool()
        {
            return None;
        }
    }
    let len = info
        .szDevice
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info.szDevice.len());
    Some(String::from_utf16_lossy(&info.szDevice[..len]))
}

#[cfg(test)]
mod tests;
