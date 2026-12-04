//! Monitors (docs/shell-design.md 4.3). Pure: [`diff`] of two enumerations and [`wanted`], which bars should exist.
//! OS: [`enumerate`]. Monitors are keyed by their device name (`\\.\DISPLAY1`), which survives a handle change.

use std::ffi::c_void;

use dbb_config::{DockMonitor, Monitors};
use windows::{
    core::BOOL,
    Win32::{
        Foundation::{LPARAM, RECT},
        Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW},
        UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
    },
};

use crate::bar::Rect;

/// `MONITORINFOF_PRIMARY`.
const PRIMARY_FLAG: u32 = 1;

#[derive(Clone, Debug)]
pub struct MonitorDesc {
    /// `MONITORINFOEXW.szDevice`.
    pub device: String,
    /// The `HMONITOR` as an integer. Not part of a monitor's identity (it can change on a display change).
    pub handle: isize,
    /// `rcMonitor`, physical pixels.
    pub rect: Rect,
    /// Effective DPI (96 = 100 %).
    pub dpi: u32,
    pub primary: bool,
}

impl MonitorDesc {
    fn same(&self, other: &Self) -> bool {
        self.rect == other.rect && self.dpi == other.dpi && self.primary == other.primary
    }

    /// For `dbb_win::backdrop::fullscreen` and friends.
    pub fn info(&self) -> dbb_win::monitor::MonitorInfo {
        dbb_win::monitor::MonitorInfo {
            handle: self.handle,
            x: self.rect.left,
            y: self.rect.top,
            w: self.rect.width().max(0) as u32,
            h: self.rect.height().max(0) as u32,
            refresh_hz: 0,
        }
    }
}

/// One difference between two enumerations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Added(String),
    Removed(String),
    /// Same device, other rectangle (moved or a new resolution).
    Moved(String),
    /// Same device, other DPI.
    Rescaled(String),
    /// The device became the primary monitor.
    PrimaryChanged(String),
}

/// What changed from `old` to `new`, in the order added, removed, then per device moved, rescaled, primary.
pub fn diff(old: &[MonitorDesc], new: &[MonitorDesc]) -> Vec<Change> {
    let find = |list: &'_ [MonitorDesc], d: &str| list.iter().position(|m| m.device == d);
    let mut out = Vec::new();
    for m in new {
        if find(old, &m.device).is_none() {
            out.push(Change::Added(m.device.clone()));
        }
    }
    for m in old {
        if find(new, &m.device).is_none() {
            out.push(Change::Removed(m.device.clone()));
        }
    }
    for m in new {
        let Some(i) = find(old, &m.device) else { continue };
        let o = &old[i];
        if o.same(m) {
            continue;
        }
        if o.rect != m.rect {
            out.push(Change::Moved(m.device.clone()));
        }
        if o.dpi != m.dpi {
            out.push(Change::Rescaled(m.device.clone()));
        }
        if m.primary && !o.primary {
            out.push(Change::PrimaryChanged(m.device.clone()));
        }
    }
    out
}

/// The settings that decide which bars exist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub top_bar_enabled: bool,
    pub monitors: Monitors,
    pub dock_enabled: bool,
    pub dock_monitor: DockMonitor,
}

/// The bars that should exist, by monitor device name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    pub top_bars: Vec<String>,
    pub dock: Option<String>,
}

fn primary(monitors: &[MonitorDesc]) -> Option<&MonitorDesc> {
    monitors.iter().find(|m| m.primary).or_else(|| monitors.first())
}

/// A top bar on every monitor (`monitors = all`) or on the primary one; one dock on the primary monitor, or
/// (`dock.monitor = follow`) where it is now while that monitor exists. A dock whose monitor is gone goes to the
/// primary monitor.
pub fn wanted(monitors: &[MonitorDesc], policy: &Policy, dock_now: Option<&str>) -> Wanted {
    let Some(prim) = primary(monitors) else { return Wanted::default() };
    let top_bars = if !policy.top_bar_enabled {
        Vec::new()
    } else {
        match policy.monitors {
            Monitors::All => monitors.iter().map(|m| m.device.clone()).collect(),
            Monitors::Primary => vec![prim.device.clone()],
        }
    };
    let dock = policy.dock_enabled.then(|| match (policy.dock_monitor, dock_now) {
        (DockMonitor::Follow, Some(d)) if monitors.iter().any(|m| m.device == d) => d.to_string(),
        _ => prim.device.clone(),
    });
    Wanted { top_bars, dock }
}

/// `--only-monitor` (standalone, for development): the one monitor that gets bars; the others are ignored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Only {
    Primary,
    /// Any monitor that is not the primary one (the first of them).
    Secondary,
    /// A device name such as `\\.\DISPLAY2`, or just `DISPLAY2`; case-insensitive.
    Device(String),
}

impl Only {
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "primary" => Only::Primary,
            "secondary" => Only::Secondary,
            _ => Only::Device(s.to_string()),
        }
    }
}

/// The monitors that remain under `--only-monitor`: none when nothing matches (no bars, nothing reserved).
pub fn restrict(monitors: Vec<MonitorDesc>, only: Option<&Only>) -> Vec<MonitorDesc> {
    let Some(only) = only else { return monitors };
    let pick = |m: &MonitorDesc| match only {
        Only::Primary => m.primary,
        Only::Secondary => !m.primary,
        Only::Device(d) => {
            let (d, dev) = (d.to_ascii_lowercase(), m.device.to_ascii_lowercase());
            dev == d || dev.trim_start_matches("\\\\.\\") == d.trim_start_matches("\\\\.\\")
        }
    };
    monitors.into_iter().filter(|m| pick(m)).take(1).collect()
}

/// Every attached monitor, in the system's order.
pub fn enumerate() -> Vec<MonitorDesc> {
    unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` is the `&mut Vec<isize>` of `enumerate`, alive for the call.
        unsafe { &mut *(lparam.0 as *mut Vec<isize>) }.push(m.0 as isize);
        BOOL(1)
    }
    let mut handles: Vec<isize> = Vec::new();
    // SAFETY: the callback only pushes into `handles`, which outlives the call.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(add), LPARAM(&mut handles as *mut Vec<isize> as isize)) };
    handles.into_iter().filter_map(describe).collect()
}

fn describe(handle: isize) -> Option<MonitorDesc> {
    let monitor = HMONITOR(handle as *mut c_void);
    let mut info = MONITORINFOEXW {
        monitorInfo: MONITORINFO { cbSize: size_of::<MONITORINFOEXW>() as u32, ..Default::default() },
        ..Default::default()
    };
    // SAFETY: `info` is a live local with `cbSize` set to the extended size, which the cast pointer's callee reads.
    if !unsafe { GetMonitorInfoW(monitor, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO) }.as_bool() {
        return None;
    }
    let len = info.szDevice.iter().position(|&c| c == 0).unwrap_or(info.szDevice.len());
    let device = String::from_utf16_lossy(&info.szDevice[..len]);
    let (mut dx, mut dy) = (0u32, 0u32);
    // SAFETY: the out parameters are live locals. A failure leaves 96 (100 %).
    let dpi = match unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) } {
        Ok(()) if dx > 0 => dx,
        _ => 96,
    };
    let r = info.monitorInfo.rcMonitor;
    Some(MonitorDesc {
        device,
        handle,
        rect: Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom },
        dpi,
        primary: info.monitorInfo.dwFlags & PRIMARY_FLAG != 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(device: &str, left: i32, right: i32, dpi: u32, primary: bool) -> MonitorDesc {
        MonitorDesc {
            device: device.into(),
            handle: left as isize,
            rect: Rect { left, top: 0, right, bottom: 1440 },
            dpi,
            primary,
        }
    }

    fn two() -> Vec<MonitorDesc> {
        vec![m("D1", 0, 2560, 96, true), m("D2", -2560, 0, 96, false)]
    }

    const ALL: Policy =
        Policy { top_bar_enabled: true, monitors: Monitors::All, dock_enabled: true, dock_monitor: DockMonitor::Primary };

    #[test]
    fn nothing_changed_means_no_changes_even_when_the_handles_did() {
        let mut new = two();
        new[0].handle = 99;
        assert!(diff(&two(), &new).is_empty());
    }

    #[test]
    fn added_removed_moved_rescaled_and_primary_are_told_apart() {
        let old = two();
        let mut new = two();
        new.push(m("D3", 2560, 5120, 144, false));
        assert_eq!(diff(&old, &new), [Change::Added("D3".into())]);
        assert_eq!(diff(&new, &old), [Change::Removed("D3".into())]);

        let mut moved = two();
        moved[1].rect = Rect { left: -1920, top: 0, right: 0, bottom: 1080 };
        assert_eq!(diff(&old, &moved), [Change::Moved("D2".into())]);

        let mut scaled = two();
        scaled[1].dpi = 144;
        assert_eq!(diff(&old, &scaled), [Change::Rescaled("D2".into())]);

        let mut swapped = two();
        swapped[0].primary = false;
        swapped[1].primary = true;
        assert_eq!(diff(&old, &swapped), [Change::PrimaryChanged("D2".into())]);
    }

    #[test]
    fn a_resolution_change_with_a_new_scale_is_moved_and_rescaled() {
        let mut new = two();
        new[0].rect.right = 1920;
        new[0].dpi = 120;
        assert_eq!(diff(&two(), &new), [Change::Moved("D1".into()), Change::Rescaled("D1".into())]);
    }

    #[test]
    fn hot_plug_order_is_added_then_removed() {
        let old = vec![m("D1", 0, 2560, 96, true), m("D2", -2560, 0, 96, false)];
        let new = vec![m("D1", 0, 2560, 96, true), m("D3", 2560, 5120, 96, false)];
        assert_eq!(diff(&old, &new), [Change::Added("D3".into()), Change::Removed("D2".into())]);
    }

    #[test]
    fn a_top_bar_per_monitor_and_one_dock_on_the_primary() {
        let w = wanted(&two(), &ALL, None);
        assert_eq!(w.top_bars, ["D1", "D2"]);
        assert_eq!(w.dock.as_deref(), Some("D1"));
    }

    #[test]
    fn monitors_primary_gives_one_top_bar_and_the_settings_switch_bars_off() {
        let p = Policy { monitors: Monitors::Primary, ..ALL };
        assert_eq!(wanted(&two(), &p, None).top_bars, ["D1"]);
        let off = Policy { top_bar_enabled: false, dock_enabled: false, ..ALL };
        assert_eq!(wanted(&two(), &off, None), Wanted::default());
    }

    #[test]
    fn the_dock_of_a_removed_monitor_goes_to_the_primary_monitor() {
        let follow = Policy { dock_monitor: DockMonitor::Follow, ..ALL };
        // Follow keeps the dock where it is while its monitor exists...
        assert_eq!(wanted(&two(), &follow, Some("D2")).dock.as_deref(), Some("D2"));
        // ...and `primary` always puts it on the primary monitor...
        assert_eq!(wanted(&two(), &ALL, Some("D2")).dock.as_deref(), Some("D1"));
        // ...and when its monitor is unplugged it falls back to the primary one.
        let one = vec![m("D1", 0, 2560, 96, true)];
        assert_eq!(wanted(&one, &follow, Some("D2")).dock.as_deref(), Some("D1"));
    }

    #[test]
    fn only_monitor_keeps_one_monitor_and_the_dock_goes_there() {
        let devices = |o: Option<&Only>| restrict(two(), o).into_iter().map(|m| m.device).collect::<Vec<_>>();
        assert_eq!(devices(None), ["D1", "D2"]);
        assert_eq!(devices(Some(&Only::Primary)), ["D1"]);
        assert_eq!(devices(Some(&Only::Secondary)), ["D2"]);
        assert_eq!(devices(Some(&Only::parse("d2"))), ["D2"]);
        assert_eq!(devices(Some(&Only::parse("nope"))), Vec::<String>::new());
        // On the secondary monitor alone the "primary" fallback puts the dock and the one top bar there.
        let w = wanted(&restrict(two(), Some(&Only::Secondary)), &ALL, None);
        assert_eq!(w.top_bars, ["D2"]);
        assert_eq!(w.dock.as_deref(), Some("D2"));
    }

    #[test]
    fn only_monitor_matches_a_full_device_name() {
        let monitors = vec![m("\\\\.\\DISPLAY1", 0, 2560, 96, true), m("\\\\.\\DISPLAY2", -2560, 0, 96, false)];
        let got = restrict(monitors.clone(), Some(&Only::parse("DISPLAY2")));
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].device, "\\\\.\\DISPLAY2");
        assert_eq!(restrict(monitors, Some(&Only::parse("\\\\.\\display1")))[0].device, "\\\\.\\DISPLAY1");
    }

    #[test]
    fn a_new_primary_takes_the_dock_and_no_monitors_means_no_bars() {
        let mut swapped = two();
        swapped[0].primary = false;
        swapped[1].primary = true;
        assert_eq!(wanted(&swapped, &ALL, Some("D1")).dock.as_deref(), Some("D2"));
        assert_eq!(wanted(&[], &ALL, None), Wanted::default());
    }
}
