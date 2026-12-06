//! Monitors (docs/shell-design.md 4.3). Pure: [`diff`] of two enumerations and [`wanted`], which bars should exist.
//! OS: [`enumerate`]. Monitors are keyed by their device name (`\\.\DISPLAY1`), which survives a handle change.

use std::ffi::c_void;

use dbb_config::{DockMonitor, Monitors};
use windows::{
    core::BOOL,
    Win32::{
        Foundation::{LPARAM, RECT},
        Graphics::Gdi::{
            EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
        },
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
    /// The display's refresh rate when it was enumerated, never 0 ([`refresh_or_default`]); a display change
    /// (`WM_DISPLAYCHANGE`) enumerates again.
    pub refresh_hz: u32,
    pub primary: bool,
}

impl MonitorDesc {
    fn same(&self, other: &Self) -> bool {
        self.rect == other.rect
            && self.dpi == other.dpi
            && self.primary == other.primary
            && self.refresh_hz == other.refresh_hz
    }

    /// For `dbb_win::backdrop::fullscreen` and friends: no system call (it is asked per bar per sync). `refresh_hz` is
    /// the display's rate as enumerated, never 0: the backdrop's window animation counts in compositor frames of
    /// `1000 / refresh_hz` ms.
    pub fn info(&self) -> dbb_win::monitor::MonitorInfo {
        dbb_win::monitor::MonitorInfo {
            handle: self.handle,
            x: self.rect.left,
            y: self.rect.top,
            w: self.rect.width().max(0) as u32,
            h: self.rect.height().max(0) as u32,
            refresh_hz: self.refresh_hz,
        }
    }
}

/// The refresh rate assumed when the system does not say (0).
const DEFAULT_REFRESH_HZ: u32 = 60;

fn refresh_or_default(hz: u32) -> u32 {
    if hz == 0 {
        DEFAULT_REFRESH_HZ
    } else {
        hz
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
    /// Same device, other refresh rate (the sources are made again for it).
    Refreshed(String),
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
        let Some(i) = find(old, &m.device) else {
            continue;
        };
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
        if o.refresh_hz != m.refresh_hz {
            out.push(Change::Refreshed(m.device.clone()));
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
    /// One device for `primary` and `follow`, every monitor for `all`.
    pub docks: Vec<String>,
}

fn primary(monitors: &[MonitorDesc]) -> Option<&MonitorDesc> {
    monitors
        .iter()
        .find(|m| m.primary)
        .or_else(|| monitors.first())
}

/// A top bar on every monitor (`monitors = all`) or on the primary one; one dock on the primary monitor, or
/// (`dock.monitor = follow`) where it is now while that monitor exists, or (`dock.monitor = all`) one on every
/// monitor. A dock whose monitor is gone goes to the primary monitor (`follow`, `primary`).
pub fn wanted(monitors: &[MonitorDesc], policy: &Policy, dock_now: Option<&str>) -> Wanted {
    let Some(prim) = primary(monitors) else {
        return Wanted::default();
    };
    let top_bars = if !policy.top_bar_enabled {
        Vec::new()
    } else {
        match policy.monitors {
            Monitors::All => monitors.iter().map(|m| m.device.clone()).collect(),
            Monitors::Primary => vec![prim.device.clone()],
        }
    };
    let docks = match (policy.dock_enabled, policy.dock_monitor, dock_now) {
        (false, ..) => Vec::new(),
        (true, DockMonitor::All, _) => monitors.iter().map(|m| m.device.clone()).collect(),
        (true, DockMonitor::Follow, Some(d)) if monitors.iter().any(|m| m.device == d) => {
            vec![d.to_string()]
        }
        _ => vec![prim.device.clone()],
    };
    Wanted { top_bars, docks }
}

/// The settings ask for no bar at all (both disabled) while there are monitors: the guard has nothing to wait for. With no
/// monitor (none attached, `--only-monitor` matching nothing) the answer is `false`: no bar could show, which is not the
/// user's choice, so the Windows taskbar stays.
pub fn none_wanted(monitors: &[MonitorDesc], policy: &Policy, dock_now: Option<&str>) -> bool {
    let w = wanted(monitors, policy, dock_now);
    !monitors.is_empty() && w.top_bars.is_empty() && w.docks.is_empty()
}

/// What to do with the dock bars that exist (`have`, by device) to reach the ones wanted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DockPlan {
    /// The bar of a device that is wanted and has one stays.
    pub keep: Vec<String>,
    /// A bar of a device that is no longer wanted takes over a wanted device without one: it only moves, and stays
    /// registered (S1b: one `QUERYPOS` + `SETPOS` on the new monitor). `(from, to)`.
    pub moves: Vec<(String, String)>,
    /// Wanted devices that get a new bar.
    pub create: Vec<String>,
    /// Bars to `ABM_REMOVE` and destroy: the extra bars of a device that has several (the first one stays), then the
    /// bars of devices that are not wanted and have nobody to take their place. One entry per bar.
    pub retire: Vec<String>,
}

/// Pairs the unwanted bars with the wanted devices that have none (a dock that changes monitor keeps its
/// registration), creates the rest and retires what is left over, duplicates included. Order follows `have` and
/// `wanted`.
pub fn plan_docks(have: &[String], wanted: &[String]) -> DockPlan {
    let mut plan = DockPlan::default();
    let mut seen: Vec<&String> = Vec::new();
    let mut orphans: Vec<&String> = Vec::new();
    for d in have {
        if !wanted.contains(d) {
            orphans.push(d);
        } else if seen.contains(&d) {
            plan.retire.push(d.clone());
        } else {
            seen.push(d);
        }
    }
    let mut orphans = orphans.into_iter();
    for to in wanted {
        if seen.contains(&to) {
            plan.keep.push(to.clone());
        } else {
            match orphans.next() {
                Some(from) => plan.moves.push((from.clone(), to.clone())),
                None => plan.create.push(to.clone()),
            }
        }
    }
    plan.retire.extend(orphans.cloned());
    plan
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
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(add),
            LPARAM(&mut handles as *mut Vec<isize> as isize),
        )
    };
    handles.into_iter().filter_map(describe).collect()
}

fn describe(handle: isize) -> Option<MonitorDesc> {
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
    let device = String::from_utf16_lossy(&info.szDevice[..len]);
    let (mut dx, mut dy) = (0u32, 0u32);
    // SAFETY: the out parameters are live locals. A failure leaves 96 (100 %).
    let dpi = match unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) } {
        Ok(()) if dx > 0 => dx,
        _ => 96,
    };
    let r = info.monitorInfo.rcMonitor;
    // A system that does not say (a failed call) is taken as 60 Hz until the next enumeration.
    let refresh_hz =
        refresh_or_default(dbb_win::monitor::monitor_info(monitor).map_or(0, |m| m.refresh_hz));
    Some(MonitorDesc {
        device,
        handle,
        rect: Rect {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        },
        dpi,
        refresh_hz,
        primary: info.monitorInfo.dwFlags & PRIMARY_FLAG != 0,
    })
}

#[cfg(test)]
mod tests;
