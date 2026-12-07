//! The connected monitors, for the Animation frame rate card: device name, refresh rate, primary or not. Read when the
//! window opens and when Windows says the display configuration changed (`UserEvent::DesktopChanged`), never polled.

use std::ffi::c_void;

use windows::{
    core::BOOL,
    Win32::{
        Foundation::{LPARAM, RECT},
        Graphics::Gdi::{
            EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
        },
    },
};

use crate::fps::{sorted, Display};

/// `MONITORINFOF_PRIMARY`.
const PRIMARY_FLAG: u32 = 1;

/// Every attached monitor, in the order of their numbers.
pub fn connected() -> Vec<Display> {
    unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` is the `&mut Vec<isize>` of `connected`, alive for the call.
        unsafe { &mut *(lparam.0 as *mut Vec<isize>) }.push(m.0 as isize);
        BOOL(1)
    }
    let mut handles: Vec<isize> = Vec::new();
    // SAFETY: the callback only pushes into `handles`, which outlives the call.
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(add),
            LPARAM(&mut handles as *mut Vec<isize> as isize),
        )
    };
    sorted(handles.into_iter().filter_map(describe).collect())
}

fn describe(handle: isize) -> Option<Display> {
    let monitor = HMONITOR(handle as *mut c_void);
    let mut info = MONITORINFOEXW {
        monitorInfo: MONITORINFO {
            cbSize: size_of::<MONITORINFOEXW>() as u32,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: `info` is a live local with `cbSize` set to the extended size, which the cast pointer's callee reads.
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
    let len = info
        .szDevice
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info.szDevice.len());
    Some(Display {
        device: String::from_utf16_lossy(&info.szDevice[..len]),
        refresh_hz: dbb_win::monitor::monitor_info(monitor).map_or(0, |m| m.refresh_hz),
        primary: info.monitorInfo.dwFlags & PRIMARY_FLAG != 0,
    })
}
