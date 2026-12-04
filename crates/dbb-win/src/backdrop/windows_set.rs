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
        UI::{
            HiDpi::GetDpiForWindow,
            WindowsAndMessaging::{EnumWindows, GetClassNameW, GetWindowRect},
        },
    },
};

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

/// `GetWindowRect` of a window, `None` when it is gone.
pub fn window_rect(hwnd_value: isize) -> Option<Rect> {
    let mut r = RECT::default();
    // SAFETY: `r` is a live local; the call only writes through the pointer.
    unsafe { GetWindowRect(hwnd(hwnd_value), &mut r) }.ok()?;
    Some(Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    })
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

/// The shadow margin of window `h`: its DPI's reach. A window that is gone has DPI 0, which
/// counts as 96.
pub fn window_margin(h: isize) -> Margin {
    // SAFETY: a plain call with a handle by value.
    shadow_margin(unsafe { GetDpiForWindow(hwnd(h)) })
}

/// The rectangle of window `h` (at `rect`) together with its shadow.
pub fn reach(h: isize, rect: Rect) -> Rect {
    window_margin(h).grow(rect)
}

/// The windows below `mirror` that intersect `region`, bottom to top. `own` are windows of ours
/// that are never part of the backdrop (the glass, its input window, the mirror).
///
/// A window whose shadow alone reaches the region is in the list. An opaque window that covers
/// the part of the region on a monitor ends the list's bottom: nothing below it can show.
pub fn behind(mirror: isize, region: Region, own: &[isize]) -> Vec<WinEntry> {
    let clip = region.rect();
    let all = top_level_windows();
    let below = match all.iter().position(|&h| h == mirror) {
        Some(i) => &all[i + 1..],
        // The mirror is not enumerated (being created or destroyed): nothing is known.
        None => return Vec::new(),
    };
    let mut out: Vec<WinEntry> = below
        .iter()
        .filter(|h| !own.contains(h) && **h != mirror)
        .filter_map(|&h| {
            if WindowFacts::read(h).skip_reason().is_some() {
                return None;
            }
            let rect = window_rect(h)?;
            reach(h, rect).intersect(&clip)?;
            Some(WinEntry { hwnd: h, rect })
        })
        .collect();
    out.reverse();
    // The part of the region that is on a monitor: what an opaque window has to cover.
    let (cx, cy) = (region.x + (region.w / 2) as i32, region.y + (region.h / 2) as i32);
    let visible = monitor_at(cx, cy)
        .and_then(|m| clip.intersect(&Rect::of_monitor(&m)))
        .unwrap_or(clip);
    cull_occluded(out, &visible, is_opaque)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_desktop_has_windows() {
        let all = top_level_windows();
        assert!(!all.is_empty());
        assert!(all.iter().all(|&h| h != 0));
    }

    #[test]
    fn a_mirror_that_is_not_in_the_z_order_has_nothing_behind_it() {
        let region = Region { x: 0, y: 0, w: 100, h: 50 };
        assert!(behind(1, region, &[]).is_empty());
    }

    #[test]
    fn a_window_that_is_gone_has_no_rect_and_the_default_margin() {
        assert_eq!(window_rect(1), None);
        assert_eq!(window_margin(1), shadow_margin(96));
    }
}
