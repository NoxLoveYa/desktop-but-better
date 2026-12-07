//! Which windows are behind the glass: [`behind`] lists them, bottom to top.
//!
//! It walks `EnumWindows` (the system's z-order, top to bottom) and cuts it to the windows
//! *below* the mirror that matter: not skipped by the fidelity rule
//! ([`WindowFacts::skip_reason`](super::fidelity::WindowFacts::skip_reason)), not ours, with a
//! rectangle whose DWM shadow reaches the region. A window hidden under opaque windows that cover
//! its part of the region is in the list, marked culled. Bottom to top is the order a compositor draws them in. Windows above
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
    fidelity::{
        border_size, corner_size, cull_covered, frame_covers, hwnd, inside_border, occluder_index,
        CullTrace, HasRect, WindowFacts,
    },
    geometry::{shadow_margin, Margin, Rect, Region},
};
use crate::monitor::{monitor_at, MonitorInfo};

mod shape;

use shape::cover_shape;
pub use shape::window_is_opaque;

/// A window behind the glass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WinEntry {
    /// The window (`HWND` as an integer).
    pub hwnd: isize,
    /// `GetWindowRect` when the list was made.
    pub rect: Rect,
    /// The occlusion cull found it hidden by opaque windows above it: its thumbnail stays registered, in its place of
    /// the z-order, but is not visible (a hidden thumbnail costs DWM no mirror frame, `docs/gpu-pass.md` 7.3), so what
    /// uncovers it is a property change and not a new registration.
    pub culled: bool,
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

/// The shadow margin at `dpi` (0 counts as 96), or none when `shadows` is off.
fn margin_at(dpi: u32, shadows: bool) -> Margin {
    if shadows {
        shadow_margin(dpi)
    } else {
        Margin::ZERO
    }
}

/// The shadow margin of window `h`: its DPI's reach (a window that is gone has DPI 0, which counts
/// as 96), or none when `shadows` is off (the plain window rectangle, for A/B measurements). The
/// DPI is not read when `shadows` is off.
pub fn window_margin(h: isize, shadows: bool) -> Margin {
    if shadows {
        margin_at(window_dpi(h), true)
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
    /// Windows that count as translucent for the occlusion cull and so hide nothing: one that is fading in, one in a move
    /// or size loop, one that is changing its zoom state, one whose thumbnail is DWM's placeholder (it shows nothing in
    /// the mirror). What is under them stays in the list until that is over.
    pub animating: &'a dyn Fn(isize) -> bool,
    /// Mark every window hidden by the opaque windows above it ([`WinEntry::culled`]): below one that covers the region
    /// alone, and below several that cover it together.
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
    /// The windows below the mirror that matter for the region, bottom to top; the ones the occlusion cull hides have
    /// [`WinEntry::culled`] set.
    pub entries: Vec<WinEntry>,
    /// Every window below the mirror (ours excluded), bottom to top, the region not looked at: what
    /// is under a window that leaves, whether or not it reaches the region (an exiting window keeps
    /// its place above the first of them that is in the list).
    pub order: Vec<isize>,
    /// The windows that hide a culled entry: what is hidden depends on where those are, so a change of one of them must
    /// make a new list ([`CullTrace::uncovered_by`]).
    pub cull: CullTrace,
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
    Some(WinEntry {
        hwnd: h,
        rect,
        culled: false,
    })
}

/// Whether window `h` at `rect`, with its shadow when `shadows`, touches `clip`.
pub fn touches(h: isize, rect: Rect, shadows: bool, clip: &Rect) -> bool {
    reach(h, rect, shadows).intersect(clip).is_some()
}

/// The windows below `mirror` that intersect `region`, bottom to top, and the whole order under the
/// mirror. `own` are windows of ours that are never part of the backdrop (the glass, its input
/// window, the mirror).
///
/// A window whose shadow alone reaches the region is in the list. A window that the opaque windows above it hide
/// (alone or together) stays in the list with [`WinEntry::culled`] set: nothing of it can
/// show, and its thumbnail is registered hidden.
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
                cull: CullTrace::default(),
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
    let mut cull = CullTrace::default();
    if rules.occlusion_cull {
        let monitor = region_monitor(region);
        let visible = visible_on(region, monitor.as_ref());
        let screen = monitor.as_ref().map(region_screen);
        entries = cull_hidden(entries, &visible, screen.as_ref(), rules, &mut cull);
    }
    Behind {
        entries,
        order,
        cull,
    }
}

/// A list entry with the DPI and zoom state of its window, read once: the shadow reach, the corner size and the square
/// test all use them.
struct Judged {
    entry: WinEntry,
    dpi: u32,
    zoomed: bool,
}

impl Judged {
    /// The window with its shadow (when `shadows`): where it can show.
    fn reach(&self, shadows: bool) -> Rect {
        margin_at(self.dpi, shadows).grow(self.entry.rect)
    }
}

impl HasRect for Judged {
    fn hwnd(&self) -> isize {
        self.entry.hwnd
    }

    fn rect(&self) -> Rect {
        self.entry.rect
    }
}

/// The occlusion cull of [`behind`] on `entries` (bottom to top), `visible` being the part of the region on a monitor:
/// first every window below the highest one whose visible frame covers `visible` alone ([`hides_region`]), then every
/// window whose part of `visible` the opaque windows above it cover together ([`cull_covered`]). The windows found are
/// marked [`WinEntry::culled`], and `cull` gets who hides them.
fn cull_hidden(
    entries: Vec<WinEntry>,
    visible: &Rect,
    screen: Option<&RegionScreen>,
    rules: &Rules,
    cull: &mut CullTrace,
) -> Vec<WinEntry> {
    let animating = rules.animating;
    let mut judged: Vec<Judged> = entries
        .into_iter()
        .map(|entry| Judged {
            dpi: window_dpi(entry.hwnd),
            zoomed: is_zoomed(entry.hwnd),
            entry,
        })
        .collect();
    let alone = |j: &Judged| {
        window_is_opaque(j.entry.hwnd)
            && !animating(j.entry.hwnd)
            && hides_region(j, visible, screen)
    };
    let from = occluder_index(&judged, visible, alone).unwrap_or(0);
    if from > 0 {
        let hides_something = judged[..from]
            .iter()
            .any(|j| j.reach(rules.shadows).intersect(visible).is_some());
        let h = judged[from].entry.hwnd;
        let frame = judged_frame(frame_bounds(h), || window_rect(h), screen.map(|s| &s.rect));
        if let Some(frame) = frame.filter(|_| hides_something) {
            cull.covers.push((h, frame));
        }
        for j in &mut judged[..from] {
            j.entry.culled = true;
        }
    }
    let found = cull_covered(
        &judged[from..],
        visible,
        |j| j.reach(rules.shadows),
        |j| cover_shape(j, visible, screen, animating),
    );
    cull.merge(found.trace);
    for (j, culled) in judged[from..].iter_mut().zip(found.culled) {
        j.entry.culled = culled;
    }
    judged.into_iter().map(|j| j.entry).collect()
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

/// True when a window with visible frame `frame` has square corners: it is maximised (`zoomed`), or its frame covers the
/// monitor `screen` (fullscreen).
fn is_square(zoomed: bool, frame: &Rect, screen: Option<&RegionScreen>) -> bool {
    zoomed || screen.is_some_and(|s| frame.covers(&s.rect))
}

/// `IsZoomed` of window `h` (false when the window is gone).
pub fn is_zoomed(h: isize) -> bool {
    // SAFETY: a plain call with a handle by value; a stale handle gives false.
    unsafe { IsZoomed(hwnd(h)) }.as_bool()
}

/// The DPI the corners and border of a window of DPI `dpi` are drawn at ([`corner_size`], [`border_size`]): the larger of
/// that and the monitor's (a window that is not DPI aware is drawn at the monitor's scale).
fn drawn_dpi(dpi: u32, screen: Option<&RegionScreen>) -> u32 {
    dpi.max(screen.map_or(0, |s| s.dpi))
}

/// True when window `j` hides all of `visible` with what it shows: its visible frame (not `GetWindowRect`, which
/// holds the invisible resize border) covers it outside the rounded corners ([`frame_covers`]) and outside its translucent
/// border ring ([`inside_border`], not for a square window). A window whose frame DWM
/// cannot say, or whose frame does not cover `visible`, covers nothing (decided before any other OS call). Maximised and
/// fullscreen (frame covers `screen`, the monitor `visible` is on) windows have square corners; the corner size
/// follows the larger of the window's DPI and that monitor's.
fn hides_region(j: &Judged, visible: &Rect, screen: Option<&RegionScreen>) -> bool {
    let h = j.entry.hwnd;
    let Some(frame) = judged_frame(frame_bounds(h), || window_rect(h), screen.map(|s| &s.rect))
    else {
        return false;
    };
    if !frame.covers(visible) {
        return false;
    }
    let square = is_square(j.zoomed, &frame, screen);
    let drawn = drawn_dpi(j.dpi, screen);
    // The border on the edge of a rounded window's frame is translucent: a region on it shows what is below.
    (square || inside_border(&frame, border_size(drawn), visible))
        && frame_covers(frame, square, corner_size(drawn), visible)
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
