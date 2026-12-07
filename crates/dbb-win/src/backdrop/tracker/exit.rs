//! Where a window that leaves keeps its thumbnail, and when a held-back rebuild is due.
//!
//! A window that is hidden or destroyed is not in the window list any more, but DWM draws its fade
//! over what is below it, in its old slot of the z-order. These are the pure rules that keep that
//! slot ([`merge_exiting`], [`under_of`]) and that wait for the end of the exit animations before a
//! rebuild would register a leaving thumbnail again ([`deferred_rebuild_due`]).

use super::super::{anim::Animation, windows_set::WinEntry};

/// Puts every animation that is leaving back into `list` (bottom to top), directly above the first
/// window of its `under` that is in the list, at the bottom when none is. A window that is in the
/// list already stays where it is.
pub fn merge_exiting<'a>(
    list: &mut Vec<WinEntry>,
    exiting: impl IntoIterator<Item = &'a Animation>,
) {
    for a in exiting {
        if list.iter().any(|e| e.hwnd == a.hwnd) {
            continue;
        }
        let at = a
            .under
            .iter()
            .find_map(|u| list.iter().position(|e| e.hwnd == *u))
            .map_or(0, |i| i + 1);
        list.insert(
            at,
            WinEntry {
                hwnd: a.hwnd,
                rect: a.rect,
                culled: false,
            },
        );
    }
}

/// The windows below `h` in `order` (bottom to top), nearest first.
pub fn under_of(order: &[isize], h: isize) -> Vec<isize> {
    match order.iter().position(|&w| w == h) {
        Some(i) => order[..i].iter().rev().copied().collect(),
        None => Vec::new(),
    }
}

/// A rebuild that was held back is made when the last exit animation is over.
pub fn deferred_rebuild_due(dirty: bool, exiting: usize) -> bool {
    dirty && exiting == 0
}

#[cfg(test)]
mod tests;
