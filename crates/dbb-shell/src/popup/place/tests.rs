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
