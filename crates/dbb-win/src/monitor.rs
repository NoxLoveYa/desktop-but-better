//! Monitors: which one contains a point, and where it is on the virtual desktop.

use windows::Win32::{
    Foundation::POINT,
    Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    },
};

/// One monitor: its handle and its rectangle on the virtual desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MonitorInfo {
    /// `HMONITOR` as an integer, so it can be compared and sent between threads.
    pub handle: isize,
    /// Virtual-desktop rectangle in physical pixels: left.
    pub x: i32,
    /// Virtual-desktop rectangle in physical pixels: top.
    pub y: i32,
    /// Width in physical pixels.
    pub w: u32,
    /// Height in physical pixels.
    pub h: u32,
}

/// The monitor that contains a virtual-desktop point (nearest one if it is outside all).
pub fn monitor_at(x: i32, y: i32) -> Option<MonitorInfo> {
    // SAFETY: a plain call with a point by value; the system owns the returned handle.
    let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    monitor_info(monitor)
}

/// The rectangle of `monitor`, or `None` when the system does not know the handle.
pub fn monitor_info(monitor: HMONITOR) -> Option<MonitorInfo> {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a live local with `cbSize` set; the call only writes through it.
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return None;
    }
    let r = info.rcMonitor;
    Some(MonitorInfo {
        handle: monitor.0 as isize,
        x: r.left,
        y: r.top,
        w: (r.right - r.left) as u32,
        h: (r.bottom - r.top) as u32,
    })
}
