//! Which windows are behind the glass: [`behind`] lists them, bottom to top.
//!
//! It walks `EnumWindows` (the system's z-order, top to bottom) and cuts it to the windows
//! *below* the mirror that matter: not skipped by the fidelity rule
//! ([`WindowFacts::skip_reason`](super::fidelity::WindowFacts::skip_reason)), not ours, with a
//! rectangle whose DWM shadow reaches the region, and not hidden under an opaque window that
//! covers the whole region. Bottom to top is the order a compositor draws them in. Windows above
//! the mirror (so above the glass) are not behind it and never in the list: that keeps the glass
//! out of the backdrop, and so does a popup that is above the glass.

use windows::{
    core::BOOL,
    Win32::{
        Foundation::{LPARAM, RECT},
        Graphics::{
            Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS},
            Gdi::HMONITOR,
        },
        UI::{
            HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI},
            WindowsAndMessaging::{
                EnumWindows, GetClassNameW, GetWindowRect, GetWindowThreadProcessId,
                InternalGetWindowText, IsZoomed,
            },
        },
    },
};

use std::ffi::c_void;

use super::{
    fidelity::{corner_size, cull_occluded, frame_covers, hwnd, is_opaque, HasRect, WindowFacts},
    geometry::{shadow_margin, Margin, Rect, Region},
};
use crate::monitor::{monitor_at, MonitorInfo};

/// A window behind the glass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WinEntry {
    /// The window (`HWND` as an integer).
    pub hwnd: isize,
    /// `GetWindowRect` when the list was made.
    pub rect: Rect,
}

impl HasRect for WinEntry {
    fn hwnd(&self) -> isize {
        self.hwnd
    }

    fn rect(&self) -> Rect {
        self.rect
    }
}

fn rect_from(r: RECT) -> Rect {
    Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

/// `GetWindowRect` of a window, `None` when it is gone.
pub fn window_rect(hwnd_value: isize) -> Option<Rect> {
    let mut r = RECT::default();
    // SAFETY: `r` is a live local; the call only writes through the pointer.
    unsafe { GetWindowRect(hwnd(hwnd_value), &mut r) }.ok()?;
    Some(rect_from(r))
}

/// The window's `DWMWA_EXTENDED_FRAME_BOUNDS` (the visible frame, without the invisible resize
/// border), when DWM answers.
pub fn frame_bounds(h: isize) -> Option<Rect> {
    let mut r = RECT::default();
    // SAFETY: `r` is a live local and the size passed is that of a `RECT`, which is what the
    // attribute writes.
    unsafe {
        DwmGetWindowAttribute(
            hwnd(h),
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        )
    }
    .ok()?;
    Some(rect_from(r))
}

unsafe extern "system" fn collect(h: windows::Win32::Foundation::HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` is the `&mut Vec<isize>` passed by `top_level_windows`, alive for the
    // whole `EnumWindows` call.
    let list = unsafe { &mut *(lparam.0 as *mut Vec<isize>) };
    list.push(h.0 as isize);
    BOOL(1)
}

/// Every top-level window, topmost first (the z-order).
pub fn top_level_windows() -> Vec<isize> {
    let mut list: Vec<isize> = Vec::with_capacity(128);
    // SAFETY: the callback only pushes into `list`, which outlives the call.
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut list as *mut Vec<isize> as isize)) };
    list
}

/// The window's class name (empty when the window is gone).
pub fn class_name(h: isize) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: `buf` is a live local slice the call writes into.
    let n = unsafe { GetClassNameW(hwnd(h), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// The window's title (empty when it has none or is gone).
pub fn title(h: isize) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: `buf` is a live local slice the call writes into.
    let n = unsafe { InternalGetWindowText(hwnd(h), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// The DPI of window `h` (0 when the window is gone).
pub fn window_dpi(h: isize) -> u32 {
    // SAFETY: a plain call with a handle by value.
    unsafe { GetDpiForWindow(hwnd(h)) }
}

/// The shadow margin of window `h`: its DPI's reach (a window that is gone has DPI 0, which counts
/// as 96), or none when `shadows` is off (the plain window rectangle, for A/B measurements).
pub fn window_margin(h: isize, shadows: bool) -> Margin {
    if shadows {
        shadow_margin(window_dpi(h))
    } else {
        Margin::ZERO
    }
}

/// The rectangle of window `h` (at `rect`) together with its shadow.
pub fn reach(h: isize, rect: Rect, shadows: bool) -> Rect {
    window_margin(h, shadows).grow(rect)
}

/// How [`behind`] cuts the z-order.
pub struct Rules<'a> {
    /// Windows that count as translucent for the occlusion cull: a window that is fading in hides
    /// nothing yet, so what is under it stays in the list until its animation is over.
    pub animating: &'a dyn Fn(isize) -> bool,
    /// Drop every window below the highest opaque one that covers the region.
    pub occlusion_cull: bool,
    /// Count a window's DWM shadow as part of it ([`window_margin`]).
    pub shadows: bool,
    /// Only the windows this accepts are listed (measurements on a desktop where another program
    /// renders continuously); `None`: every window.
    pub include: Option<&'a dyn Fn(isize) -> bool>,
    /// Every window of this process id is left out, besides the explicit `own` list (see
    /// [`MirrorOptions::skip_own_process`](super::options::MirrorOptions::skip_own_process)). `None`: only `own`.
    pub skip_process: Option<u32>,
}

/// The process that owns window `h` (0 when the window is gone).
pub fn window_process(h: isize) -> u32 {
    let mut pid = 0u32;
    // SAFETY: a plain call with a handle by value and a live out pointer; a stale handle leaves 0.
    unsafe { GetWindowThreadProcessId(hwnd(h), Some(&mut pid)) };
    pid
}

/// `h` never shows in the backdrop: it is in the explicit list, or (`skip_process`) it belongs to that process. Pure:
/// `process_of` is asked only when a process is skipped.
pub fn is_left_out(
    h: isize,
    own: &[isize],
    skip_process: Option<u32>,
    process_of: impl Fn(isize) -> u32,
) -> bool {
    own.contains(&h) || skip_process.is_some_and(|pid| process_of(h) == pid)
}

/// The window list of a rebuild.
pub struct Behind {
    /// The windows below the mirror that matter for the region, bottom to top.
    pub entries: Vec<WinEntry>,
    /// Every window below the mirror (ours excluded), bottom to top, the region not looked at: what
    /// is under a window that leaves, whether or not it reaches the region (an exiting window keeps
    /// its place above the first of them that is in the list).
    pub order: Vec<isize>,
}

/// The list entry of window `h` at `rect` (`None`: gone) when its shadow `margin` reaches `clip` and `skipped` (the
/// fidelity rule, a DWM query per window) says no. The cheap rectangle test runs first, so a window nowhere near
/// the region costs no query.
fn entry_if_reaching(
    h: isize,
    rect: Option<Rect>,
    margin: Margin,
    clip: &Rect,
    skipped: impl FnOnce() -> bool,
) -> Option<WinEntry> {
    let rect = rect?;
    margin.grow(rect).intersect(clip)?;
    if skipped() {
        return None;
    }
    Some(WinEntry { hwnd: h, rect })
}

/// Whether window `h` at `rect`, with its shadow when `shadows`, touches `clip`.
pub fn touches(h: isize, rect: Rect, shadows: bool, clip: &Rect) -> bool {
    reach(h, rect, shadows).intersect(clip).is_some()
}

/// The windows below `mirror` that intersect `region`, bottom to top, and the whole order under the
/// mirror. `own` are windows of ours that are never part of the backdrop (the glass, its input
/// window, the mirror).
///
/// A window whose shadow alone reaches the region is in the list. An opaque window that covers
/// the part of the region on a monitor ends the list's bottom: nothing below it can show.
pub fn behind(mirror: isize, region: Region, own: &[isize], rules: &Rules) -> Behind {
    let clip = region.rect();
    let all = top_level_windows();
    let below = match all.iter().position(|&h| h == mirror) {
        Some(i) => &all[i + 1..],
        // The mirror is not enumerated (being created or destroyed): nothing is known.
        None => {
            return Behind {
                entries: Vec::new(),
                order: Vec::new(),
            }
        }
    };
    let left_out = |h: isize| is_left_out(h, own, rules.skip_process, window_process);
    let order: Vec<isize> = below
        .iter()
        .rev()
        .copied()
        .filter(|&h| !left_out(h))
        .collect();
    let mut entries: Vec<WinEntry> = below
        .iter()
        .filter(|&&h| !left_out(h) && h != mirror)
        .filter(|&&h| rules.include.is_none_or(|accept| accept(h)))
        .filter_map(|&h| {
            let margin = window_margin(h, rules.shadows);
            entry_if_reaching(h, window_rect(h), margin, &clip, || {
                WindowFacts::read(h).skip_reason().is_some()
            })
        })
        .collect();
    entries.reverse();
    if rules.occlusion_cull {
        let animating = rules.animating;
        let monitor = region_monitor(region);
        let visible = visible_on(region, monitor.as_ref());
        let screen = monitor.as_ref().map(region_screen);
        entries = cull_occluded(entries, &visible, |h| {
            is_opaque(h) && !animating(h) && hides_region(h, &visible, screen.as_ref())
        });
    }
    Behind { entries, order }
}

/// The monitor a rebuild's region is on, read once: its rectangle (a window whose frame covers it is fullscreen) and its
/// effective DPI (0 when the system does not say).
struct RegionScreen {
    rect: Rect,
    dpi: u32,
}

/// The frame [`hides_region`] judges: DWM's visible frame; when DWM cannot say, the window rectangle of a window that
/// fills the monitor (`screen`): a fullscreen window has no invisible resize border, so the two are the same. Without
/// the fallback a game whose DWM query fails would hide nothing, and the glass would mirror it and every window below.
fn judged_frame(
    dwm: Option<Rect>,
    window: impl FnOnce() -> Option<Rect>,
    screen: Option<&Rect>,
) -> Option<Rect> {
    dwm.or_else(|| window().filter(|w| screen.is_some_and(|s| w.covers(s))))
        .filter(|f| f.width() > 0 && f.height() > 0)
}

/// True when window `h` hides all of `visible` with what it shows: its visible frame (not `GetWindowRect`, which
/// holds the invisible resize border) covers it outside the rounded corners ([`frame_covers`]). A window whose frame DWM
/// cannot say, or whose frame does not cover `visible`, covers nothing (decided before any other OS call). Maximised and
/// fullscreen (frame covers `screen`, the monitor `visible` is on) windows have square corners; the corner size
/// follows the larger of the window's DPI and that monitor's.
fn hides_region(h: isize, visible: &Rect, screen: Option<&RegionScreen>) -> bool {
    let Some(frame) = judged_frame(frame_bounds(h), || window_rect(h), screen.map(|s| &s.rect))
    else {
        return false;
    };
    if !frame.covers(visible) {
        return false;
    }
    // SAFETY: a plain call with a handle by value; a stale handle gives false.
    let zoomed = unsafe { IsZoomed(hwnd(h)) }.as_bool();
    let fullscreen = screen.is_some_and(|s| frame.covers(&s.rect));
    let dpi = window_dpi(h).max(screen.map_or(0, |s| s.dpi));
    frame_covers(frame, zoomed || fullscreen, corner_size(dpi), visible)
}

/// The monitor that holds the centre of `region` (the nearest one when it is on none).
fn region_monitor(region: Region) -> Option<MonitorInfo> {
    let (cx, cy) = (
        region.x + (region.w / 2) as i32,
        region.y + (region.h / 2) as i32,
    );
    monitor_at(cx, cy)
}

/// The monitor's rectangle and effective DPI, for [`hides_region`].
fn region_screen(m: &MonitorInfo) -> RegionScreen {
    let (mut dx, mut dy) = (0u32, 0u32);
    // SAFETY: a plain call with a handle by value and live out pointers; a stale handle fails and leaves 0.
    let dpi = unsafe {
        GetDpiForMonitor(
            HMONITOR(m.handle as *mut c_void),
            MDT_EFFECTIVE_DPI,
            &mut dx,
            &mut dy,
        )
    }
    .map_or(0, |()| dx);
    RegionScreen {
        rect: Rect::of_monitor(m),
        dpi,
    }
}

/// The part of `region` that is on `monitor`; the whole region when it is on none.
fn visible_on(region: Region, monitor: Option<&MonitorInfo>) -> Rect {
    let clip = region.rect();
    monitor
        .and_then(|m| clip.intersect(&Rect::of_monitor(m)))
        .unwrap_or(clip)
}

/// The part of `region` that is on a monitor: what an opaque window has to cover to hide what is
/// below it.
pub fn visible_region(region: Region) -> Rect {
    visible_on(region, region_monitor(region).as_ref())
}

#[cfg(test)]
mod tests;
