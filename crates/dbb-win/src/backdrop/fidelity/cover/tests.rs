use super::*;

fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
    Rect {
        left: l,
        top: t,
        right: rr,
        bottom: b,
    }
}

struct Entry(isize, Rect);

impl HasRect for Entry {
    fn hwnd(&self) -> isize {
        self.0
    }
    fn rect(&self) -> Rect {
        self.1
    }
}

fn hwnds(v: Vec<Entry>) -> Vec<isize> {
    v.into_iter().map(|e| e.0).collect()
}

/// Every window is opaque with the given corner; its reach is its rectangle grown by `shadow`.
fn cull(list: Vec<Entry>, visible: Rect, corner: i32, shadow: i32) -> Vec<isize> {
    hwnds(cull_covered(
        list,
        &visible,
        |e| {
            r(
                e.1.left - shadow,
                e.1.top - shadow,
                e.1.right + shadow,
                e.1.bottom + shadow,
            )
        },
        |e| Some((e.1, corner)),
    ))
}

#[test]
fn two_windows_side_by_side_hide_what_is_under_them() {
    let visible = r(100, 100, 300, 160);
    let list = vec![
        Entry(1, r(0, 0, 1000, 1000)),
        Entry(2, r(0, 0, 200, 1000)),
        Entry(3, r(200, 0, 400, 1000)),
    ];
    // Neither 2 nor 3 covers the region alone; together they do. The big window below is hidden.
    assert_eq!(cull(list, visible, 0, 0), vec![2, 3]);
}

#[test]
fn a_gap_between_the_windows_keeps_what_shows_through_it() {
    let visible = r(100, 100, 300, 160);
    let list = vec![
        Entry(1, r(0, 0, 1000, 1000)),
        Entry(2, r(0, 0, 200, 1000)),
        Entry(3, r(201, 0, 400, 1000)),
    ];
    assert_eq!(cull(list, visible, 0, 0), vec![1, 2, 3]);
}

#[test]
fn a_gap_of_one_pixel_anywhere_keeps_the_window() {
    let visible = r(100, 100, 300, 160);
    // Three windows leave only the pixel row 159 of the region uncovered.
    let list = vec![
        Entry(1, r(0, 0, 1000, 1000)),
        Entry(2, r(0, 0, 200, 159)),
        Entry(3, r(200, 0, 400, 159)),
    ];
    assert_eq!(cull(list, visible, 0, 0), vec![1, 2, 3]);
}

#[test]
fn a_window_that_does_not_hide_hides_nothing() {
    let visible = r(100, 100, 300, 160);
    let list = vec![
        Entry(1, r(0, 0, 1000, 1000)),
        Entry(2, r(0, 0, 200, 1000)),
        Entry(3, r(200, 0, 400, 1000)),
    ];
    // 3 is translucent (or animating): 1 shows through it.
    let kept = cull_covered(list, &visible, |e| e.1, |e| (e.0 != 3).then_some((e.1, 0)));
    assert_eq!(hwnds(kept), vec![1, 2, 3]);
}

#[test]
fn rounded_corners_leave_the_corner_squares_uncovered() {
    // The region sits at the junction of two windows' corners: the notch between the arcs shows what is below.
    let visible = r(190, 0, 210, 10);
    let list = vec![
        Entry(1, r(0, 0, 1000, 1000)),
        Entry(2, r(0, 0, 200, 1000)),
        Entry(3, r(200, 0, 400, 1000)),
    ];
    assert_eq!(cull(list, visible, 8, 0), vec![1, 2, 3]);
    // Away from the corners the same windows hide it.
    let visible = r(190, 40, 210, 50);
    let list = vec![
        Entry(1, r(0, 0, 1000, 1000)),
        Entry(2, r(0, 0, 200, 1000)),
        Entry(3, r(200, 0, 400, 1000)),
    ];
    assert_eq!(cull(list, visible, 8, 0), vec![2, 3]);
}

#[test]
fn the_shadow_of_a_window_must_be_covered_too() {
    let visible = r(100, 100, 300, 160);
    // Window 1 is under the region, but its shadow (20 px) reaches beyond the covers' top edge at y = 110... covers
    // start at y 110, so the strip 100..110 shows it.
    let list = vec![
        Entry(1, r(150, 120, 250, 140)),
        Entry(2, r(0, 110, 200, 1000)),
        Entry(3, r(200, 110, 400, 1000)),
    ];
    assert_eq!(cull(list, visible, 0, 20), vec![1, 2, 3]);
    // Covers that reach the top of the region hide the shadow as well.
    let list = vec![
        Entry(1, r(150, 120, 250, 140)),
        Entry(2, r(0, 100, 200, 1000)),
        Entry(3, r(200, 100, 400, 1000)),
    ];
    assert_eq!(cull(list, visible, 0, 20), vec![2, 3]);
}

#[test]
fn a_window_that_misses_the_region_is_kept_and_a_hidden_one_hides_nobody() {
    let visible = r(100, 100, 300, 160);
    // 1 is nowhere near the region: not judged, kept.
    let list = vec![
        Entry(1, r(500, 500, 600, 600)),
        Entry(2, r(0, 0, 1000, 1000)),
    ];
    assert_eq!(cull(list, visible, 0, 0), vec![1, 2]);
    // 2 is hidden by 3 and 4; 1 below is hidden as well. 3 and 4 are what shows.
    let list = vec![
        Entry(1, r(120, 120, 280, 150)),
        Entry(2, r(0, 0, 1000, 1000)),
        Entry(3, r(0, 0, 200, 1000)),
        Entry(4, r(200, 0, 400, 1000)),
    ];
    assert_eq!(cull(list, visible, 0, 0), vec![3, 4]);
}

#[test]
fn the_shape_of_an_opaque_window_loses_only_the_corners() {
    assert_eq!(
        opaque_shape(r(0, 0, 100, 50), 8),
        vec![r(8, 0, 92, 50), r(0, 8, 100, 42)]
    );
    // A corner bigger than half the shorter side is cut down to it.
    assert_eq!(opaque_shape(r(0, 0, 100, 20), 50), vec![r(10, 0, 90, 20)]);
    assert_eq!(opaque_shape(r(0, 0, 100, 50), 0).len(), 2);
}

#[test]
fn a_rectangle_minus_holes_is_what_is_left() {
    let need = r(0, 0, 10, 10);
    assert!(is_covered(need, &[r(0, 0, 10, 5), r(0, 5, 10, 10)]));
    assert!(is_covered(need, &[r(-5, -5, 20, 20)]));
    assert!(!is_covered(need, &[r(0, 0, 10, 5), r(0, 6, 10, 10)]));
    assert!(!is_covered(need, &[]));
    assert_eq!(minus(need, &r(20, 20, 30, 30)), vec![need], "no overlap");
    let rest = minus(need, &r(3, 3, 7, 7));
    assert_eq!(
        rest.iter().map(|p| p.width() * p.height()).sum::<i32>(),
        100 - 16
    );
}
