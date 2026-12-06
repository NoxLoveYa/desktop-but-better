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
mod tests {
    use super::super::super::{anim::Kind, geometry::Rect};
    use super::*;

    fn rect(l: i32, t: i32, r: i32, b: i32) -> Rect {
        Rect {
            left: l,
            top: t,
            right: r,
            bottom: b,
        }
    }

    fn entry(hwnd: isize) -> WinEntry {
        WinEntry {
            hwnd,
            rect: rect(0, 0, 10, 10),
        }
    }

    fn leaving(hwnd: isize, under: &[isize]) -> Animation {
        Animation {
            hwnd,
            kind: Kind::Close,
            t0: 0,
            rect: rect(5, 5, 50, 50),
            dpi_scale: 1.0,
            under: under.to_vec(),
            from: None,
            visible: None,
            button: None,
        }
    }

    fn hwnds(list: &[WinEntry]) -> Vec<isize> {
        list.iter().map(|e| e.hwnd).collect()
    }

    #[test]
    fn a_leaving_window_goes_back_above_the_window_that_was_below_it() {
        let mut list = vec![entry(1), entry(2), entry(4)];
        // 3 was between 2 and 4: it goes back there, with the rectangle it had.
        merge_exiting(&mut list, [&leaving(3, &[2, 1])]);
        assert_eq!(hwnds(&list), vec![1, 2, 3, 4]);
        assert_eq!(list[2].rect, rect(5, 5, 50, 50));
    }

    #[test]
    fn a_leaving_window_whose_neighbour_is_gone_uses_the_next_one_down_or_the_bottom() {
        // The window below it (9) is not in the list (culled, or gone too): the next one down is.
        let mut list = vec![entry(1), entry(2)];
        merge_exiting(&mut list, [&leaving(3, &[9, 2, 1])]);
        assert_eq!(hwnds(&list), vec![1, 2, 3]);
        // None of them is: the bottom.
        let mut list = vec![entry(1), entry(2)];
        merge_exiting(&mut list, [&leaving(3, &[9, 8])]);
        assert_eq!(hwnds(&list), vec![3, 1, 2]);
        // Nothing known below it: the bottom too.
        let mut list = vec![entry(1)];
        merge_exiting(&mut list, [&leaving(3, &[])]);
        assert_eq!(hwnds(&list), vec![3, 1]);
    }

    #[test]
    fn a_window_that_is_in_the_list_stays_where_it_is_and_several_leave_together() {
        let mut list = vec![entry(1), entry(3), entry(4)];
        merge_exiting(&mut list, [&leaving(3, &[1])]);
        assert_eq!(hwnds(&list), vec![1, 3, 4]);
        // Two leaving windows over the same neighbour end up above it, the later one nearer to it.
        let mut list = vec![entry(1), entry(5)];
        merge_exiting(&mut list, [&leaving(2, &[1]), &leaving(3, &[1])]);
        assert_eq!(hwnds(&list), vec![1, 3, 2, 5]);
        // A closed cover window: what was under it is in the list again, the window goes over it.
        let mut list = vec![entry(1), entry(2)];
        merge_exiting(&mut list, [&leaving(8, &[2, 1])]);
        assert_eq!(hwnds(&list), vec![1, 2, 8]);
    }

    #[test]
    fn the_windows_under_a_window_are_listed_nearest_first() {
        let order = [10, 20, 30, 40];
        assert_eq!(under_of(&order, 30), vec![20, 10]);
        assert_eq!(under_of(&order, 10), Vec::<isize>::new());
        assert!(under_of(&order, 99).is_empty());
    }

    #[test]
    fn a_held_back_rebuild_is_made_when_the_last_exit_animation_is_over() {
        // Nothing was held back: nothing to do, whatever is leaving.
        assert!(!deferred_rebuild_due(false, 0));
        assert!(!deferred_rebuild_due(false, 2));
        // Held back: not while a window still leaves, then at once.
        assert!(!deferred_rebuild_due(true, 1));
        assert!(!deferred_rebuild_due(true, 3));
        assert!(deferred_rebuild_due(true, 0));
    }
}
