//! Monitors: which one contains a point, and where it is on the virtual desktop.

use std::ffi::c_void;

use windows::{
    core::{BOOL, PCWSTR},
    Win32::{
        Foundation::{LPARAM, POINT, RECT},
        Graphics::Gdi::{
            EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW, MonitorFromPoint, DEVMODEW,
            ENUM_CURRENT_SETTINGS, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
            MONITOR_DEFAULTTONEAREST,
        },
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
    /// Current refresh rate in Hz (0 when the system does not say).
    pub refresh_hz: u32,
}

/// The monitor that contains a virtual-desktop point (nearest one if it is outside all).
pub fn monitor_at(x: i32, y: i32) -> Option<MonitorInfo> {
    // SAFETY: a plain call with a point by value; the system owns the returned handle.
    let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    monitor_info(monitor)
}

/// A monitor that is not the primary one (the first by enumeration order), `None` on a
/// one-monitor desktop. For tests that must not touch the primary monitor.
pub fn secondary_monitor() -> Option<MonitorInfo> {
    unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` is the `&mut Vec<isize>` of `secondary_monitor`, alive for the call.
        let list = unsafe { &mut *(lparam.0 as *mut Vec<isize>) };
        list.push(m.0 as isize);
        BOOL(1)
    }
    let mut all: Vec<isize> = Vec::new();
    // SAFETY: the callback only pushes into `all`, which outlives the call.
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(add),
            LPARAM(&mut all as *mut Vec<isize> as isize),
        )
    };
    let primary = monitor_at(0, 0)?.handle;
    all.into_iter()
        .filter(|&m| m != primary)
        .find_map(|m| monitor_info(HMONITOR(m as *mut c_void)))
}

/// The rectangle of `monitor`, or `None` when the system does not know the handle.
pub fn monitor_info(monitor: HMONITOR) -> Option<MonitorInfo> {
    let mut info = MONITORINFOEXW {
        monitorInfo: MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFOEXW>() as u32,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: `info` is a live local with `cbSize` set to the extended size, which is what the
    // cast pointer's callee reads.
    if !unsafe {
        GetMonitorInfoW(
            monitor,
            &mut info as *mut MONITORINFOEXW as *mut MONITORINFO,
        )
    }
    .as_bool()
    {
        return None;
    }
    let r = info.monitorInfo.rcMonitor;
    let mut mode = DEVMODEW {
        dmSize: std::mem::size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // SAFETY: `szDevice` is a NUL-terminated device name and `mode` a live local with `dmSize` set.
    let refresh_hz = if unsafe {
        EnumDisplaySettingsW(
            PCWSTR(info.szDevice.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut mode,
        )
    }
    .as_bool()
    {
        mode.dmDisplayFrequency
    } else {
        0
    };
    Some(MonitorInfo {
        handle: monitor.0 as isize,
        x: r.left,
        y: r.top,
        w: (r.right - r.left) as u32,
        h: (r.bottom - r.top) as u32,
        refresh_hz,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_primary_monitor_has_a_size_and_a_refresh_rate() {
        let m = monitor_at(0, 0).expect("a monitor");
        assert!(m.w > 0 && m.h > 0);
        assert!(m.refresh_hz > 0, "{m:?}");
    }
}
