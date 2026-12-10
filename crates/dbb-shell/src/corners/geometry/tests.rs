use super::*;

fn r(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
    Rect {
        left,
        top,
        right,
        bottom,
    }
}

/// The (monitor, corner) pairs of `true_corners`.
fn names(monitors: &[Rect]) -> Vec<(usize, Corner)> {
    true_corners(monitors)
        .into_iter()
        .map(|(i, c, _)| (i, c))
        .collect()
}

use Corner::{BottomLeft, BottomRight, TopLeft, TopRight};

#[test]
fn a_single_monitor_has_its_four_corners_at_its_last_pixels() {
    let got = true_corners(&[r(0, 0, 1920, 1080)]);
    let want = [
        (0, TopLeft, POINT { x: 0, y: 0 }),
        (0, TopRight, POINT { x: 1919, y: 0 }),
        (0, BottomLeft, POINT { x: 0, y: 1079 }),
        (0, BottomRight, POINT { x: 1919, y: 1079 }),
    ];
    assert_eq!(got, want);
}

#[test]
fn side_by_side_at_equal_height_each_monitor_keeps_its_outer_corners() {
    let m = [r(0, 0, 1920, 1080), r(1920, 0, 3840, 1080)];
    assert_eq!(
        names(&m),
        [
            (0, TopLeft),
            (0, BottomLeft),
            (1, TopRight),
            (1, BottomRight)
        ]
    );
}

#[test]
fn side_by_side_with_unequal_heights_keeps_the_corner_below_the_shorter_one() {
    // The left monitor is taller: below the right one's bottom edge its right corner is a wall the cursor stops at.
    let m = [r(0, 0, 1920, 1080), r(1920, 0, 3840, 900)];
    let got = names(&m);
    assert_eq!(
        got,
        [
            (0, TopLeft),
            (0, BottomLeft),
            (0, BottomRight),
            (1, TopRight),
            (1, BottomRight)
        ]
    );
    // The right monitor's bottom-left pixel (1920, 899) has the left monitor beside it: not a corner.
    assert!(!got.contains(&(1, BottomLeft)));
}

#[test]
fn a_vertical_offset_frees_the_corners_that_no_longer_touch() {
    let m = [r(0, 0, 1920, 1080), r(1920, 200, 3840, 1280)];
    let got = names(&m);
    // Left: its top-right pixel has nothing to the right (the neighbour starts 200 px lower); its bottom-right has the
    // neighbour beside it.
    assert!(got.contains(&(0, TopRight)));
    assert!(!got.contains(&(0, BottomRight)));
    // Right: its top-left pixel (1920, 200) has the left monitor beside it; its bottom-left (1920, 1279) does not.
    assert!(!got.contains(&(1, TopLeft)));
    assert!(got.contains(&(1, BottomLeft)));
    assert_eq!(got.len(), 6);
}

#[test]
fn stacked_monitors_lose_the_corners_on_the_shared_edge() {
    let m = [r(0, 0, 1920, 1080), r(0, 1080, 1920, 2160)];
    assert_eq!(
        names(&m),
        [
            (0, TopLeft),
            (0, TopRight),
            (1, BottomLeft),
            (1, BottomRight)
        ]
    );
}

#[test]
fn three_monitors_in_an_l_keep_only_the_corners_the_cursor_stops_in() {
    // 0 and 1 side by side on top; 2 under 0.
    let m = [
        r(0, 0, 1920, 1080),
        r(1920, 0, 3840, 1080),
        r(0, 1080, 1920, 2160),
    ];
    let got = names(&m);
    assert_eq!(
        got,
        [
            (0, TopLeft),
            (1, TopRight),
            // Monitor 1's bottom-left has monitor 0 beside it; its bottom-right has nothing below or beside it.
            (1, BottomRight),
            (2, BottomLeft),
            (2, BottomRight),
        ]
    );
}

#[test]
fn two_monitors_touching_only_diagonally_lose_those_two_corners() {
    // The right monitor starts one row lower, where the left one ends: the left monitor's bottom-right pixel
    // (1919, 1079) has the other's top-left pixel (1920, 1080) diagonally.
    let m = [r(0, 0, 1920, 1080), r(1920, 1080, 3840, 2160)];
    let got = names(&m);
    assert!(!got.contains(&(0, BottomRight)));
    assert!(!got.contains(&(1, TopLeft)));
    assert_eq!(got.len(), 6);
}

#[test]
fn monitors_off_the_origin_and_empty_rectangles() {
    let m = [r(-1920, 0, 0, 1080), r(0, 0, 0, 0)];
    let got = true_corners(&m);
    assert_eq!(got.len(), 4);
    assert_eq!(got[1].2, POINT { x: -1, y: 0 });
}

#[test]
fn no_monitors_no_corners() {
    assert!(true_corners(&[]).is_empty());
}

#[test]
fn wanted_keeps_the_true_corners_with_an_action() {
    let m = [r(0, 0, 1920, 1080), r(1920, 0, 3840, 1080)];
    let cfg = HotCorners {
        top_left: CornerAction::Lock,
        top_right: CornerAction::TaskView,
        bottom_left: CornerAction::None,
        bottom_right: CornerAction::ShowDesktop,
        ..HotCorners::default()
    };
    let got = wanted(&cfg, &m);
    // Monitor 0's top-right is bound but touches monitor 1: no window. Monitor 1's top-right and bottom-right exist.
    let got: Vec<_> = got
        .iter()
        .map(|w| (w.monitor, w.corner, w.action))
        .collect();
    assert_eq!(
        got,
        [
            (0, TopLeft, CornerAction::Lock),
            (1, TopRight, CornerAction::TaskView),
            (1, BottomRight, CornerAction::ShowDesktop),
        ]
    );
}

#[test]
fn every_corner_off_wants_nothing() {
    let m = [r(0, 0, 1920, 1080)];
    assert!(wanted(&HotCorners::default(), &m).is_empty());
}

#[test]
fn the_same_place_ignores_the_action_and_the_monitor_index() {
    let a = Want {
        monitor: 0,
        corner: TopLeft,
        point: POINT { x: 0, y: 0 },
        action: CornerAction::Lock,
    };
    let b = Want {
        monitor: 1,
        action: CornerAction::TaskView,
        ..a
    };
    assert!(a.same_place(&b));
    assert!(!a.same_place(&Want {
        corner: TopRight,
        ..a
    }));
}
