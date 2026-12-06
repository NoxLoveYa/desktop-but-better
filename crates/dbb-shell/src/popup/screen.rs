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
mod tests {
    use super::*;

    #[test]
    fn the_primary_monitor_has_a_device_name() {
        let device = device_at(0, 0).expect("a monitor");
        assert!(device.starts_with(r"\\.\"), "{device}");
    }

    #[test]
    fn a_point_on_no_monitor_has_no_device() {
        assert_eq!(device_at(-2_000_000, -2_000_000), None);
    }

    #[test]
    fn the_anchor_point_is_inside_the_anchor() {
        let r = Rect {
            left: 100,
            top: 1000,
            right: 156,
            bottom: 1056,
        };
        assert_eq!(anchor_point(Anchor::Above(r)), (128, 1028));
        assert_eq!(anchor_point(Anchor::Below(r)), (128, 1028));
        assert_eq!(anchor_point(Anchor::BelowCentred(r)), (128, 1028));
        assert_eq!(anchor_point(Anchor::Point { x: 7, y: 9 }), (7, 9));
    }

    #[test]
    fn the_primary_monitor_has_a_work_area_and_a_scale() {
        let (work, dpi) = work_area_at(0, 0).expect("a monitor");
        assert!(work.width() > 0 && work.height() > 0 && dpi >= 96);
    }
}
