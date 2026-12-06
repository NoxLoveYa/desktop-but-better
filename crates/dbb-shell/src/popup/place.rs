//! Where a popup goes (docs/shell-design.md 9, W11): pure functions from an anchor, a size and the work area of a
//! monitor to the glass rectangle. Everything is in virtual-desktop pixels; `right` and `bottom` are exclusive.
//!
//! Rules: the popup stays inside the work area; when it does not fit on the side it was asked for, it flips to the
//! other side of its anchor; when it fits on neither, it keeps the side with more room and is pushed inside.

use dbb_win::backdrop::Rect;

/// What a popup opens next to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    /// Above an item (the dock's items): centred on it, its bottom edge `gap` above the item.
    Above(Rect),
    /// Below an item (the top bar's items): its left edge on the item's, its top edge `gap` below the item.
    Below(Rect),
    /// Below an item, centred on it (the top bar's popovers): its top edge `gap` below the item.
    BelowCentred(Rect),
    /// At a point (the cursor): the corner is on the point, and the popup opens the other way at the screen edges.
    Point { x: i32, y: i32 },
}

/// Pushes a `w` x `h` rectangle with its top-left at `(x, y)` inside `work`. A rectangle larger than the work area
/// keeps its top-left corner on it.
pub fn clamp_into(x: i32, y: i32, w: i32, h: i32, work: Rect) -> Rect {
    let left = x.min(work.right - w).max(work.left);
    let top = y.min(work.bottom - h).max(work.top);
    Rect {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

/// The glass rectangle of a menu or popover of `size` = (width, height) next to `anchor`, inside `work`; `gap` is the
/// distance to the anchor.
pub fn place(anchor: Anchor, size: (i32, i32), work: Rect, gap: i32) -> Rect {
    let (w, h) = size;
    match anchor {
        Anchor::Above(item) => {
            let x = item.left + (item.width() - w) / 2;
            let above = item.top - gap - h;
            let below = item.bottom + gap;
            let y = vertical(above, below, h, work);
            clamp_into(x, y, w, h, work)
        }
        Anchor::Below(item) => {
            let below = item.bottom + gap;
            let above = item.top - gap - h;
            let y = vertical(below, above, h, work);
            clamp_into(item.left, y, w, h, work)
        }
        Anchor::BelowCentred(item) => {
            let x = item.left + (item.width() - w) / 2;
            let below = item.bottom + gap;
            let above = item.top - gap - h;
            let y = vertical(below, above, h, work);
            clamp_into(x, y, w, h, work)
        }
        Anchor::Point { x, y } => {
            let left = if x + w > work.right && x - w >= work.left {
                x - w
            } else {
                x
            };
            let top = if y + h > work.bottom && y - h >= work.top {
                y - h
            } else {
                y
            };
            clamp_into(left, top, w, h, work)
        }
    }
}

/// The top edge for a popup of height `h`: `wanted` if it fits in `work`, else `other` if that fits, else whichever
/// leaves more of it inside.
fn vertical(wanted: i32, other: i32, h: i32, work: Rect) -> i32 {
    let fits = |y: i32| y >= work.top && y + h <= work.bottom;
    if fits(wanted) {
        wanted
    } else if fits(other) {
        other
    } else {
        let inside = |y: i32| (y + h).min(work.bottom) - y.max(work.top);
        if inside(other) > inside(wanted) {
            other
        } else {
            wanted
        }
    }
}

/// The glass rectangle of a submenu of `size` opened from the row at `row` (screen pixels) of the menu whose glass is
/// `parent`. It sits to the right, overlapping the parent by `overlap`; its first row lines up with the opening row
/// (`inset` is the distance from a menu's top edge to its first row). At the right edge of the work area it opens to
/// the left instead.
pub fn place_submenu(
    parent: Rect,
    row: Rect,
    size: (i32, i32),
    work: Rect,
    overlap: i32,
    inset: i32,
) -> Rect {
    let (w, h) = size;
    let right = parent.right - overlap;
    let x = if right + w <= work.right || parent.left + overlap - w < work.left {
        right
    } else {
        parent.left + overlap - w
    };
    clamp_into(x, row.top - inset, w, h, work)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
        Rect {
            left: l,
            top: t,
            right: rr,
            bottom: b,
        }
    }

    /// 1920 x 1080 with a 37 px top bar and a dock strip of 85 px: the work area.
    fn work() -> Rect {
        r(0, 37, 1920, 1080 - 85)
    }

    fn inside(a: Rect, work: Rect) -> bool {
        work.covers(&a)
    }

    #[test]
    fn a_menu_opens_above_a_dock_item_centred_on_it() {
        let item = r(900, 1000, 956, 1056);
        let m = place(Anchor::Above(item), (200, 300), work(), 8);
        assert_eq!((m.width(), m.height()), (200, 300));
        assert_eq!(m.bottom, 1000 - 8);
        assert_eq!((m.left + m.right) / 2, (item.left + item.right) / 2);
    }

    #[test]
    fn a_menu_opens_below_a_top_bar_item_on_its_left_edge() {
        let item = r(10, 5, 90, 32);
        let m = place(Anchor::Below(item), (220, 260), work(), 6);
        assert_eq!((m.left, m.top), (10, 32 + 6));
        assert!(inside(m, work()));
    }

    #[test]
    fn a_popover_hangs_below_a_top_bar_item_centred_on_it() {
        // The clock in the middle of the bar.
        let item = r(900, 5, 1020, 32);
        let m = place(Anchor::BelowCentred(item), (300, 260), work(), 6);
        assert_eq!((m.width(), m.height()), (300, 260));
        assert_eq!(m.top, 32 + 6);
        assert_eq!(m.left + m.right, item.left + item.right, "same centre");
        assert!(inside(m, work()));
        // The left-aligned anchor of the menus is unchanged.
        assert_eq!(place(Anchor::Below(item), (300, 260), work(), 6).left, 900);
    }

    #[test]
    fn a_centred_popover_is_clamped_at_both_screen_edges() {
        let near_left = place(Anchor::BelowCentred(r(4, 5, 40, 32)), (300, 260), work(), 6);
        assert_eq!(near_left.left, 0, "pushed in on the left");
        let near_right = place(
            Anchor::BelowCentred(r(1880, 5, 1916, 32)),
            (300, 260),
            work(),
            6,
        );
        assert_eq!(near_right.right, 1920, "pushed in on the right");
        assert_eq!((near_left.width(), near_right.width()), (300, 300));
    }

    #[test]
    fn a_centred_popover_on_a_monitor_left_of_the_primary_uses_negative_x() {
        // A second monitor at x -1920..0.
        let left_monitor = r(-1920, 37, 0, 1080 - 85);
        let item = r(-1000, 5, -880, 32);
        let m = place(Anchor::BelowCentred(item), (300, 260), left_monitor, 6);
        assert_eq!(m.left + m.right, item.left + item.right, "centred");
        assert!(inside(m, left_monitor));
        let edge = place(
            Anchor::BelowCentred(r(-1916, 5, -1880, 32)),
            (300, 260),
            left_monitor,
            6,
        );
        assert_eq!(edge.left, -1920);
        let right_edge = place(
            Anchor::BelowCentred(r(-40, 5, -4, 32)),
            (300, 260),
            left_monitor,
            6,
        );
        assert_eq!(right_edge.right, 0);
        // A monitor to the right of the primary one.
        let right_monitor = r(1920, 37, 3840, 1080 - 85);
        let m = place(
            Anchor::BelowCentred(r(3800, 5, 3836, 32)),
            (300, 260),
            right_monitor,
            6,
        );
        assert_eq!(m.right, 3840);
    }

    #[test]
    fn a_centred_popover_flips_above_when_there_is_no_room_below() {
        let small = r(0, 0, 800, 600);
        let m = place(
            Anchor::BelowCentred(r(300, 560, 400, 590)),
            (200, 300),
            small,
            6,
        );
        assert_eq!(m.bottom, 560 - 6);
        assert_eq!(m.left + m.right, 700);
    }

    #[test]
    fn a_menu_is_pushed_in_at_the_side_edges() {
        let near_left = place(Anchor::Above(r(0, 1000, 56, 1056)), (200, 300), work(), 8);
        assert_eq!(near_left.left, 0);
        let near_right = place(
            Anchor::Above(r(1864, 1000, 1920, 1056)),
            (200, 300),
            work(),
            8,
        );
        assert_eq!(near_right.right, 1920);
        assert!(inside(near_left, work()) && inside(near_right, work()));
    }

    #[test]
    fn a_menu_flips_to_the_other_side_of_its_anchor_when_it_does_not_fit() {
        // A dock item near the top of a small work area: not enough room above, plenty below.
        let small = r(0, 0, 800, 600);
        let item = r(300, 40, 356, 96);
        let m = place(Anchor::Above(item), (200, 300), small, 8);
        assert_eq!(m.top, 96 + 8, "flipped below");
        // A top bar item with the work area ending right under it: flips above.
        let item = r(10, 560, 90, 590);
        let m = place(Anchor::Below(item), (200, 300), small, 6);
        assert_eq!(m.bottom, 560 - 6, "flipped above");
    }

    #[test]
    fn a_menu_that_fits_nowhere_keeps_the_side_with_more_room_and_stays_inside() {
        let small = r(0, 0, 800, 400);
        let item = r(300, 100, 356, 156);
        let m = place(Anchor::Above(item), (200, 380), small, 8);
        assert!(inside(m, small), "{m:?}");
        // Taller than the work area: the top-left corner stays on it.
        let m = place(Anchor::Above(item), (200, 500), small, 8);
        assert_eq!((m.left, m.top), (300 + (56 - 200) / 2, 0));
    }

    #[test]
    fn a_menu_at_a_point_opens_the_other_way_at_the_screen_edges() {
        let w = work();
        let m = place(Anchor::Point { x: 100, y: 100 }, (200, 300), w, 0);
        assert_eq!((m.left, m.top), (100, 100));
        let m = place(Anchor::Point { x: 1900, y: 100 }, (200, 300), w, 0);
        assert_eq!(m.right, 1900, "opens to the left of the point");
        let m = place(Anchor::Point { x: 100, y: 900 }, (200, 300), w, 0);
        assert_eq!(m.bottom, 900, "opens upward");
        assert!(inside(m, w));
    }

    #[test]
    fn a_submenu_opens_to_the_right_lined_up_with_its_row() {
        let parent = r(100, 200, 300, 500);
        let row = r(106, 260, 294, 288);
        let s = place_submenu(parent, row, (180, 150), work(), 4, 6);
        assert_eq!(s.left, 300 - 4);
        assert_eq!(s.top, 260 - 6);
    }

    #[test]
    fn a_submenu_flips_left_at_the_right_edge_and_is_pushed_up_at_the_bottom() {
        let parent = r(1700, 200, 1900, 500);
        let row = r(1706, 260, 1894, 288);
        let s = place_submenu(parent, row, (180, 150), work(), 4, 6);
        assert_eq!(s.right, 1700 + 4, "opens to the left of the parent");
        let parent = r(100, 600, 300, 900);
        let row = r(106, 880, 294, 908);
        let s = place_submenu(parent, row, (180, 150), work(), 4, 6);
        assert_eq!(s.bottom, work().bottom);
        assert!(inside(s, work()));
    }

    #[test]
    fn a_submenu_that_fits_on_neither_side_stays_on_the_right() {
        let small = r(0, 0, 250, 400);
        let parent = r(10, 10, 210, 200);
        let s = place_submenu(parent, r(16, 20, 204, 48), (180, 100), small, 4, 6);
        assert_eq!(s.left, small.right - 180, "pushed in");
    }
}
