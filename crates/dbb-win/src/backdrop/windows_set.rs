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
        Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS},
        UI::{
            HiDpi::GetDpiForWindow,
            WindowsAndMessaging::{
                EnumWindows, GetClassNameW, GetWindowRect, GetWindowThreadProcessId,
                InternalGetWindowText,
            },
        },
    },
};

use std::ffi::c_void;

use super::{
    fidelity::{cull_occluded, hwnd, is_opaque, HasRect, WindowFacts},
    geometry::{shadow_margin, Margin, Rect, Region},
};
use crate::monitor::monitor_at;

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
            if WindowFacts::read(h).skip_reason().is_some() {
                return None;
            }
            let rect = window_rect(h)?;
            reach(h, rect, rules.shadows).intersect(&clip)?;
            Some(WinEntry { hwnd: h, rect })
        })
        .collect();
    entries.reverse();
    if rules.occlusion_cull {
        let animating = rules.animating;
        entries = cull_occluded(entries, &visible_region(region), |h| {
            is_opaque(h) && !animating(h)
        });
    }
    Behind { entries, order }
}

/// The part of `region` that is on a monitor: what an opaque window has to cover to hide what is
/// below it.
pub fn visible_region(region: Region) -> Rect {
    let clip = region.rect();
    let (cx, cy) = (
        region.x + (region.w / 2) as i32,
        region.y + (region.h / 2) as i32,
    );
    monitor_at(cx, cy)
        .and_then(|m| clip.intersect(&Rect::of_monitor(&m)))
        .unwrap_or(clip)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules<'a>(animating: &'a dyn Fn(isize) -> bool) -> Rules<'a> {
        Rules {
            animating,
            occlusion_cull: true,
            shadows: true,
            include: None,
            skip_process: None,
        }
    }

    #[test]
    fn a_window_is_left_out_when_listed_or_when_its_process_is_skipped() {
        let process_of = |h: isize| if h < 100 { 7 } else { 8 };
        // Listed: left out whatever the process rule says.
        assert!(is_left_out(5, &[5], None, process_of));
        assert!(is_left_out(500, &[500], Some(7), process_of));
        // Not listed, no process skipped: only the list counts (a bar's own list).
        assert!(!is_left_out(6, &[5], None, process_of));
        // A process skipped: every window of it, listed or not, made before or after the list was; others stay.
        assert!(
            is_left_out(6, &[5], Some(7), process_of),
            "a window made after the list was"
        );
        assert!(
            !is_left_out(500, &[5], Some(7), process_of),
            "another program's window"
        );
        // A window that is gone has process 0: kept, nothing of ours.
        assert!(!is_left_out(9, &[], Some(7), |_| 0));
        // The process is asked only when one is skipped.
        assert!(!is_left_out(9, &[], None, |_| panic!("not asked")));
    }

    #[test]
    fn a_window_that_is_gone_has_no_process() {
        assert_eq!(window_process(1), 0);
    }

    #[test]
    fn the_desktop_has_windows() {
        let all = top_level_windows();
        assert!(!all.is_empty());
        assert!(all.iter().all(|&h| h != 0));
    }

    #[test]
    fn a_mirror_that_is_not_in_the_z_order_has_nothing_behind_it() {
        let region = Region {
            x: 0,
            y: 0,
            w: 100,
            h: 50,
        };
        let none = |_| false;
        let found = behind(1, region, &[], &rules(&none));
        assert!(found.entries.is_empty() && found.order.is_empty());
    }

    #[test]
    fn a_window_that_is_gone_has_no_rect_and_the_default_margin() {
        assert_eq!(window_rect(1), None);
        assert_eq!(frame_bounds(1), None);
        assert_eq!(window_margin(1, true), shadow_margin(96));
        assert_eq!(window_margin(1, false), Margin::ZERO);
        assert_eq!(window_dpi(1), 0);
    }

    #[test]
    fn the_shadow_counts_as_part_of_the_window_only_when_asked() {
        let rect = Rect {
            left: 100,
            top: 100,
            right: 200,
            bottom: 200,
        };
        assert_eq!(reach(1, rect, false), rect);
        assert_eq!(reach(1, rect, true), shadow_margin(96).grow(rect));
    }

    #[test]
    fn the_visible_region_is_the_part_on_a_monitor() {
        let region = Region {
            x: 10,
            y: 10,
            w: 100,
            h: 40,
        };
        let visible = visible_region(region);
        assert!(region.rect().covers(&visible));
        assert!(visible.width() > 0 && visible.height() > 0);
    }
}
