//! The snapshot the popover reads when it opens (`docs/display-item.md` 7.1) and the shown names (7.2). Work package WP1.
//!
//! Cheap calls only, on the UI thread: `QueryDisplayConfig`, three `DisplayConfigGetDeviceInfo` reads per path, the
//! monitor list and `GetSystemMetrics`. [`names`] is pure.

use windows::{
    core::BOOL,
    Win32::{
        Devices::Display::{
            DisplayConfigGetDeviceInfo, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
            DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
            DISPLAYCONFIG_TARGET_DEVICE_NAME,
        },
        Foundation::{ERROR_ACCESS_DENIED, ERROR_SUCCESS, LPARAM, RECT},
        Graphics::Gdi::{
            EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
        },
        UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION},
    },
};

use super::topology::{current, is_internal, query_active, Win32Error};
use super::{hdr, Display, Snapshot, TargetId};

/// `MONITORINFO.dwFlags` of the primary monitor.
const MONITORINFOF_PRIMARY: u32 = 1;

/// What [`names`] needs of one display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raw {
    /// `monitorFriendlyDeviceName` when `flags.friendlyNameFromEdid` (the EDID name), else `None`.
    pub friendly: Option<String>,
    /// The GDI name of the source, `\\.\DISPLAY2`.
    pub device: String,
    pub internal: bool,
}

/// The digits that end a GDI device name: `\\.\DISPLAY12` is 12.
fn gdi_number(device: &str) -> Option<u32> {
    let digits = device.len() - device.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    device[device.len() - digits..].parse().ok()
}

/// The shown names (`docs/display-item.md` 7.2): the EDID name; "Built-in display" for an internal target without
/// one; else "Display N" from the digits of the GDI name (the position when it has none). Displays whose names are
/// equal get " (Display N)" appended, each with its own N.
pub fn names(raws: &[Raw]) -> Vec<String> {
    let number = |i: usize, raw: &Raw| gdi_number(&raw.device).unwrap_or(i as u32 + 1);
    let base: Vec<String> = raws
        .iter()
        .enumerate()
        .map(|(i, raw)| match raw.friendly.as_deref().map(str::trim) {
            Some(name) if !name.is_empty() => name.to_string(),
            _ if raw.internal => "Built-in display".to_string(),
            _ => format!("Display {}", number(i, raw)),
        })
        .collect();
    base.iter()
        .enumerate()
        .map(|(i, name)| {
            if base.iter().filter(|other| *other == name).count() > 1 {
                format!("{name} (Display {})", number(i, &raws[i]))
            } else {
                name.clone()
            }
        })
        .collect()
}

/// A monitor of the desktop, by the GDI name of its source.
struct Monitor {
    device: String,
    handle: isize,
    primary: bool,
}

fn utf16(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` is the `&mut Vec<Monitor>` of `monitors`, alive for the call.
        let list = unsafe { &mut *(lparam.0 as *mut Vec<Monitor>) };
        let mut info = MONITORINFOEXW {
            monitorInfo: MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFOEXW>() as u32,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: `info` is a live local with `cbSize` set to the extended size.
        if unsafe { GetMonitorInfoW(m, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO) }
            .as_bool()
        {
            list.push(Monitor {
                device: utf16(&info.szDevice),
                handle: m.0 as isize,
                primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
            });
        }
        BOOL(1)
    }
    let mut list: Vec<Monitor> = Vec::new();
    // SAFETY: the callback only pushes into `list`, which outlives the call.
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(add),
            LPARAM(&mut list as *mut Vec<Monitor> as isize),
        )
    };
    list
}

/// The GDI name of the source of a path (`\\.\DISPLAY1`), empty when the system does not say.
fn source_device(path: &DISPLAYCONFIG_PATH_INFO) -> String {
    let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            size: std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
            adapterId: path.sourceInfo.adapterId,
            id: path.sourceInfo.id,
        },
        ..Default::default()
    };
    // SAFETY: `name` is a live local whose header carries the structure's size.
    let rc = unsafe { DisplayConfigGetDeviceInfo(&mut name.header) };
    if rc == ERROR_SUCCESS.0 as i32 {
        utf16(&name.viewGdiDeviceName)
    } else {
        String::new()
    }
}

/// The EDID name (when the system has one) and the device path of the target of a path.
fn target_name(path: &DISPLAYCONFIG_PATH_INFO) -> (Option<String>, String) {
    let mut name = DISPLAYCONFIG_TARGET_DEVICE_NAME {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
            size: std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
            adapterId: path.targetInfo.adapterId,
            id: path.targetInfo.id,
        },
        ..Default::default()
    };
    // SAFETY: `name` is a live local whose header carries the structure's size.
    let rc = unsafe { DisplayConfigGetDeviceInfo(&mut name.header) };
    if rc != ERROR_SUCCESS.0 as i32 {
        return (None, String::new());
    }
    // SAFETY: both members of the union are a `u32`; bit 0 is `friendlyNameFromEdid`.
    let from_edid = unsafe { name.flags.Anonymous.value } & 1 != 0;
    let friendly = from_edid.then(|| utf16(&name.monitorFriendlyDeviceName));
    (friendly, utf16(&name.monitorDevicePath))
}

/// What the popover reads at open (`docs/display-item.md` 7.1). In a remote session (or when `QueryDisplayConfig` is
/// refused) `remote` is set and there are no displays; any other failure gives no displays and `remote` false. The
/// displays are in the order of the active paths, the bar's own monitor is not first yet (the caller orders them).
pub fn snapshot() -> Snapshot {
    // SAFETY: a plain call.
    let remote = unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0;
    let none = |remote| Snapshot {
        displays: Vec::new(),
        topology: None,
        remote,
    };
    if remote {
        return none(true);
    }
    let paths = match query_active() {
        Ok((paths, _)) => paths,
        Err(Win32Error(code)) => {
            log::warn!("display: QueryDisplayConfig failed: error {code}");
            return none(code == ERROR_ACCESS_DENIED.0);
        }
    };
    let monitors = monitors();
    let mut entries = Vec::with_capacity(paths.len());
    let mut raws = Vec::with_capacity(paths.len());
    for path in &paths {
        let device = source_device(path);
        let (friendly, device_path) = target_name(path);
        let internal = is_internal(path.targetInfo.outputTechnology.0);
        raws.push(Raw {
            friendly,
            device: device.clone(),
            internal,
        });
        let monitor = monitors.iter().find(|m| m.device == device);
        let target: TargetId = hdr::target_of(path.targetInfo.adapterId, path.targetInfo.id);
        entries.push(Display {
            target,
            device,
            monitor: monitor.map_or(0, |m| m.handle),
            name: String::new(),
            path: device_path,
            internal,
            primary: monitor.is_some_and(|m| m.primary),
            hdr: hdr::hdr_read(target),
        });
    }
    for (display, name) in entries.iter_mut().zip(names(&raws)) {
        display.name = name;
    }
    Snapshot {
        displays: entries,
        topology: current(&paths),
        remote: false,
    }
}

#[cfg(test)]
mod tests;
