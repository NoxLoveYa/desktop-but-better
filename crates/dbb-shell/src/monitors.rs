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
mod tests {
    use super::*;

    fn m(device: &str, left: i32, right: i32, dpi: u32, primary: bool) -> MonitorDesc {
        MonitorDesc {
            device: device.into(),
            handle: left as isize,
            rect: Rect {
                left,
                top: 0,
                right,
                bottom: 1440,
            },
            dpi,
            refresh_hz: 60,
            primary,
        }
    }

    fn two() -> Vec<MonitorDesc> {
        vec![m("D1", 0, 2560, 96, true), m("D2", -2560, 0, 96, false)]
    }

    const ALL: Policy = Policy {
        top_bar_enabled: true,
        monitors: Monitors::All,
        dock_enabled: true,
        dock_monitor: DockMonitor::Primary,
    };

    #[test]
    fn the_guard_waits_for_a_bar_unless_the_settings_ask_for_none() {
        let off = Policy {
            top_bar_enabled: false,
            dock_enabled: false,
            ..ALL
        };
        assert!(
            none_wanted(&two(), &off, None),
            "both bars disabled: nothing to wait for"
        );
        assert!(!none_wanted(
            &two(),
            &Policy {
                top_bar_enabled: true,
                ..off
            },
            None
        ));
        assert!(!none_wanted(
            &two(),
            &Policy {
                dock_enabled: true,
                ..off
            },
            None
        ));
        assert!(
            !none_wanted(&[], &off, None),
            "no monitor (none attached, --only-monitor matched nothing): not the user's choice"
        );
        assert!(!none_wanted(&[], &ALL, None));
    }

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
        moved[1].rect = Rect {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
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
        assert_eq!(
            diff(&two(), &new),
            [Change::Moved("D1".into()), Change::Rescaled("D1".into())]
        );
    }

    #[test]
    fn the_info_for_a_source_always_has_a_refresh_rate_and_asks_the_system_for_nothing() {
        // What was enumerated is what the source gets, with no call per use.
        let mut desc = m("D9", 0, 100, 96, false);
        desc.refresh_hz = 144;
        assert_eq!(desc.info().refresh_hz, 144);
        // Never 0 (a 0 makes a compositor frame 1000 ms).
        assert_eq!(refresh_or_default(0), DEFAULT_REFRESH_HZ);
        assert_eq!(refresh_or_default(144), 144);
        // A real monitor reports its own rate once, at enumeration.
        for desc in enumerate() {
            assert!(
                desc.refresh_hz > 0 && desc.info().refresh_hz == desc.refresh_hz,
                "{desc:?}"
            );
        }
    }

    #[test]
    fn a_new_refresh_rate_is_a_change_so_the_sources_start_again_for_it() {
        let mut new = two();
        new[1].refresh_hz = 144;
        assert_eq!(diff(&two(), &new), [Change::Refreshed("D2".into())]);
        assert!(diff(&new, &new).is_empty());
    }

    #[test]
    fn hot_plug_order_is_added_then_removed() {
        let old = vec![m("D1", 0, 2560, 96, true), m("D2", -2560, 0, 96, false)];
        let new = vec![m("D1", 0, 2560, 96, true), m("D3", 2560, 5120, 96, false)];
        assert_eq!(
            diff(&old, &new),
            [Change::Added("D3".into()), Change::Removed("D2".into())]
        );
    }

    #[test]
    fn a_top_bar_per_monitor_and_one_dock_on_the_primary() {
        let w = wanted(&two(), &ALL, None);
        assert_eq!(w.top_bars, ["D1", "D2"]);
        assert_eq!(w.docks, ["D1"]);
    }

    #[test]
    fn dock_monitor_all_wants_a_dock_on_every_monitor_and_follow_or_primary_one() {
        let all = Policy {
            dock_monitor: DockMonitor::All,
            ..ALL
        };
        assert_eq!(wanted(&two(), &all, None).docks, ["D1", "D2"]);
        assert_eq!(
            wanted(&two(), &all, Some("D2")).docks,
            ["D1", "D2"],
            "where the dock was does not matter"
        );
        let three = vec![
            m("D1", 0, 2560, 96, true),
            m("D2", -2560, 0, 96, false),
            m("D3", 2560, 5120, 144, false),
        ];
        assert_eq!(
            wanted(&three, &all, None).docks,
            ["D1", "D2", "D3"],
            "hot-plug adds a dock"
        );
        assert_eq!(
            wanted(&[two()[0].clone()], &all, None).docks,
            ["D1"],
            "unplug removes one"
        );
        assert_eq!(
            wanted(
                &two(),
                &Policy {
                    dock_enabled: false,
                    ..all
                },
                None
            )
            .docks,
            Vec::<String>::new()
        );
        // `--only-monitor` leaves one monitor: one dock.
        assert_eq!(
            wanted(&restrict(two(), Some(&Only::Secondary)), &all, None).docks,
            ["D2"]
        );
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_dock_plan_keeps_moves_creates_and_retires() {
        let plan = |have: &[&str], want: &[&str]| plan_docks(&names(have), &names(want));
        // primary -> all: the dock stays, one is created.
        assert_eq!(
            plan(&["D1"], &["D1", "D2"]),
            DockPlan {
                keep: names(&["D1"]),
                create: names(&["D2"]),
                ..Default::default()
            }
        );
        // all -> primary: the second dock goes (ABM_REMOVE).
        assert_eq!(
            plan(&["D1", "D2"], &["D1"]),
            DockPlan {
                keep: names(&["D1"]),
                retire: names(&["D2"]),
                ..Default::default()
            }
        );
        // follow / a new primary: the one bar only moves and stays registered.
        assert_eq!(
            plan(&["D1"], &["D2"]),
            DockPlan {
                moves: vec![("D1".into(), "D2".into())],
                ..Default::default()
            }
        );
        // all -> follow with the dock on the second monitor: the first bar goes, the second stays.
        assert_eq!(
            plan(&["D1", "D2"], &["D2"]),
            DockPlan {
                keep: names(&["D2"]),
                retire: names(&["D1"]),
                ..Default::default()
            }
        );
        // Nothing changes: nothing to do. No docks wanted: all retire.
        assert_eq!(
            plan(&["D1", "D2"], &["D1", "D2"]),
            DockPlan {
                keep: names(&["D1", "D2"]),
                ..Default::default()
            }
        );
        assert_eq!(
            plan(&["D1", "D2"], &[]),
            DockPlan {
                retire: names(&["D1", "D2"]),
                ..Default::default()
            }
        );
        assert_eq!(
            plan(&[], &["D1", "D2"]),
            DockPlan {
                create: names(&["D1", "D2"]),
                ..Default::default()
            }
        );
    }

    #[test]
    fn the_dock_plan_retires_duplicates_moves_several_and_mixes() {
        let plan = |have: &[&str], want: &[&str]| plan_docks(&names(have), &names(want));
        let moves = |list: &[(&str, &str)]| {
            list.iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect::<Vec<_>>()
        };
        // Two bars on one device: one stays, the other retires (no move: the device is wanted).
        assert_eq!(
            plan(&["D1", "D1"], &["D1"]),
            DockPlan {
                keep: names(&["D1"]),
                retire: names(&["D1"]),
                ..Default::default()
            }
        );
        // A duplicate of a device that is not wanted: one takes the wanted device, one retires.
        assert_eq!(
            plan(&["D1", "D1"], &["D2"]),
            DockPlan {
                moves: moves(&[("D1", "D2")]),
                retire: names(&["D1"]),
                ..Default::default()
            }
        );
        // Two moves at once.
        assert_eq!(
            plan(&["D1", "D2"], &["D3", "D4"]),
            DockPlan {
                moves: moves(&[("D1", "D3"), ("D2", "D4")]),
                ..Default::default()
            }
        );
        // Mixed: D1 stays, D2 takes D4's place, D3 retires.
        assert_eq!(
            plan(&["D1", "D2", "D3"], &["D1", "D4"]),
            DockPlan {
                keep: names(&["D1"]),
                moves: moves(&[("D2", "D4")]),
                retire: names(&["D3"]),
                ..Default::default()
            }
        );
        // Mixed with a creation: the one orphan D2 takes D4, D5 is created.
        assert_eq!(
            plan(&["D1", "D2"], &["D1", "D4", "D5"]),
            DockPlan {
                keep: names(&["D1"]),
                moves: moves(&[("D2", "D4")]),
                create: names(&["D5"]),
                ..Default::default()
            }
        );
        // `wanted` in another order than `have`: keep follows `wanted`.
        assert_eq!(
            plan(&["D1", "D2"], &["D2", "D1"]),
            DockPlan {
                keep: names(&["D2", "D1"]),
                ..Default::default()
            }
        );
        assert_eq!(
            plan(&["D1", "D2", "D3"], &["D3", "D4", "D1"]),
            DockPlan {
                keep: names(&["D3", "D1"]),
                moves: moves(&[("D2", "D4")]),
                ..Default::default()
            }
        );
    }

    #[test]
    fn a_dock_that_slides_in_follow_and_switches_to_all_gets_one_dock_per_device() {
        // Follow -> all while the one dock slides away from D1 toward D2: the bar is still on D1 (the slide ends
        // there), so D1 stays and D2 gets a new bar; nothing moves, so nothing registers twice.
        let plan = plan_docks(&names(&["D1"]), &names(&["D1", "D2"]));
        assert_eq!(
            plan,
            DockPlan {
                keep: names(&["D1"]),
                create: names(&["D2"]),
                ..Default::default()
            }
        );
    }

    #[test]
    fn monitors_primary_gives_one_top_bar_and_the_settings_switch_bars_off() {
        let p = Policy {
            monitors: Monitors::Primary,
            ..ALL
        };
        assert_eq!(wanted(&two(), &p, None).top_bars, ["D1"]);
        let off = Policy {
            top_bar_enabled: false,
            dock_enabled: false,
            ..ALL
        };
        assert_eq!(wanted(&two(), &off, None), Wanted::default());
    }

    #[test]
    fn the_dock_of_a_removed_monitor_goes_to_the_primary_monitor() {
        let follow = Policy {
            dock_monitor: DockMonitor::Follow,
            ..ALL
        };
        // Follow keeps the dock where it is while its monitor exists...
        assert_eq!(wanted(&two(), &follow, Some("D2")).docks, ["D2"]);
        // ...and `primary` always puts it on the primary monitor...
        assert_eq!(wanted(&two(), &ALL, Some("D2")).docks, ["D1"]);
        // ...and when its monitor is unplugged it falls back to the primary one.
        let one = vec![m("D1", 0, 2560, 96, true)];
        assert_eq!(wanted(&one, &follow, Some("D2")).docks, ["D1"]);
    }

    #[test]
    fn only_monitor_keeps_one_monitor_and_the_dock_goes_there() {
        let devices = |o: Option<&Only>| {
            restrict(two(), o)
                .into_iter()
                .map(|m| m.device)
                .collect::<Vec<_>>()
        };
        assert_eq!(devices(None), ["D1", "D2"]);
        assert_eq!(devices(Some(&Only::Primary)), ["D1"]);
        assert_eq!(devices(Some(&Only::Secondary)), ["D2"]);
        assert_eq!(devices(Some(&Only::parse("d2"))), ["D2"]);
        assert_eq!(devices(Some(&Only::parse("nope"))), Vec::<String>::new());
        // On the secondary monitor alone the "primary" fallback puts the dock and the one top bar there.
        let w = wanted(&restrict(two(), Some(&Only::Secondary)), &ALL, None);
        assert_eq!(w.top_bars, ["D2"]);
        assert_eq!(w.docks, ["D2"]);
    }

    #[test]
    fn only_monitor_matches_a_full_device_name() {
        let monitors = vec![
            m("\\\\.\\DISPLAY1", 0, 2560, 96, true),
            m("\\\\.\\DISPLAY2", -2560, 0, 96, false),
        ];
        let got = restrict(monitors.clone(), Some(&Only::parse("DISPLAY2")));
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].device, "\\\\.\\DISPLAY2");
        assert_eq!(
            restrict(monitors, Some(&Only::parse("\\\\.\\display1")))[0].device,
            "\\\\.\\DISPLAY1"
        );
    }

    #[test]
    fn a_new_primary_takes_the_dock_and_no_monitors_means_no_bars() {
        let mut swapped = two();
        swapped[0].primary = false;
        swapped[1].primary = true;
        assert_eq!(wanted(&swapped, &ALL, Some("D1")).docks, ["D2"]);
        assert_eq!(wanted(&[], &ALL, None), Wanted::default());
    }
}
