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

/// A window's reach: its rectangle grown by `shadow`.
fn grown(e: &Entry, shadow: i32) -> Rect {
    r(
        e.1.left - shadow,
        e.1.top - shadow,
        e.1.right + shadow,
        e.1.bottom + shadow,
    )
}

fn opaque(frame: Rect, corner: i32, border: i32) -> Opaque {
    Opaque {
        frame,
        corner,
        border,
    }
}

/// Every window is opaque with the given corner and border; its reach is its rectangle grown by `shadow`.
fn cull_border(
    list: Vec<Entry>,
    visible: Rect,
    (corner, border): (i32, i32),
    shadow: i32,
) -> (Vec<isize>, CullTrace) {
    let found = cull_covered(
        list,
        &visible,
        |e| grown(e, shadow),
        |e| Some(opaque(e.1, corner, border)),
    );
    (hwnds(found.kept), found.trace)
}

fn cull_trace(
    list: Vec<Entry>,
    visible: Rect,
    corner: i32,
    shadow: i32,
) -> (Vec<isize>, CullTrace) {
    cull_border(list, visible, (corner, 0), shadow)
}

fn cull(list: Vec<Entry>, visible: Rect, corner: i32, shadow: i32) -> Vec<isize> {
    cull_trace(list, visible, corner, shadow).0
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
    let kept = cull_covered(
        list,
        &visible,
        |e| e.1,
        |e| (e.0 != 3).then(|| opaque(e.1, 0, 0)),
    );
    assert_eq!(hwnds(kept.kept), vec![1, 2, 3]);
    assert!(kept.trace.is_empty());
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
        shape_rects(&opaque(r(0, 0, 100, 50), 8, 0)),
        Some([r(8, 0, 92, 50), r(0, 8, 100, 42)])
    );
    // A corner bigger than half the shorter side is cut down to it.
    assert_eq!(
        shape_rects(&opaque(r(0, 0, 100, 20), 50, 0)),
        Some([r(10, 0, 90, 20), r(0, 10, 100, 10)])
    );
    assert_eq!(
        shape_rects(&opaque(r(0, 0, 100, 50), 0, 0)),
        Some([r(0, 0, 100, 50), r(0, 0, 100, 50)])
    );
}

#[test]
fn a_frame_without_area_hides_nothing_and_a_negative_corner_does_not_panic() {
    // An inverted frame (right left of left) from another program: no shape, and no panic in the clamp.
    assert_eq!(shape_rects(&opaque(r(100, 100, 40, 90), 8, 0)), None);
    assert_eq!(shape_rects(&opaque(r(100, 100, 100, 200), 8, 0)), None);
    assert_eq!(shape_rects(&opaque(r(0, 0, 100, 0), 8, 0)), None);
    assert_eq!(shape_rects(&opaque(r(0, 0, 100, -5), 0, 0)), None);
    // A negative corner counts as none.
    assert_eq!(
        shape_rects(&opaque(r(0, 0, 100, 50), -4, 0)),
        shape_rects(&opaque(r(0, 0, 100, 50), 0, 0))
    );
    // In a cull: the inverted window hides nothing, so what is below stays; the rest is judged as before.
    let visible = r(100, 100, 300, 160);
    let list = vec![Entry(1, r(0, 0, 1000, 1000)), Entry(2, r(400, 100, 0, -50))];
    assert_eq!(cull(list, visible, 8, 0), vec![1, 2]);
    let list = vec![Entry(1, r(0, 0, 1000, 1000)), Entry(2, r(0, 0, 1000, 1000))];
    assert_eq!(cull(list, visible, -3, 0), vec![2]);
}

#[test]
fn a_rectangle_minus_holes_is_what_is_left() {
    let need = r(0, 0, 10, 10);
    assert!(is_covered(need, &[r(0, 0, 10, 5), r(0, 5, 10, 10)]));
    assert!(is_covered(need, &[r(-5, -5, 20, 20)]));
    assert!(!is_covered(need, &[r(0, 0, 10, 5), r(0, 6, 10, 10)]));
    assert!(!is_covered(need, &[]));
    assert!(!is_covered(need, &[r(20, 20, 30, 30)]), "no overlap");
    let area = |parts: [Rect; 4]| {
        parts
            .iter()
            .filter(|p| p.width() > 0 && p.height() > 0)
            .map(|p| p.width() * p.height())
            .sum::<i32>()
    };
    assert_eq!(area(pieces(need, &r(3, 3, 7, 7))), 100 - 16);
    assert_eq!(area(pieces(need, &r(0, 0, 10, 4))), 60);
    assert_eq!(area(pieces(need, &need)), 0);
}

#[test]
fn a_cover_that_misses_the_region_is_not_kept_as_a_cover() {
    let visible = r(100, 100, 300, 160);
    // 3 is in the list but its frame is outside the region: it hides nothing there. 2 and 4 together hide 1.
    let list = vec![
        Entry(1, r(0, 0, 1000, 1000)),
        Entry(2, r(0, 0, 200, 1000)),
        Entry(3, r(500, 500, 600, 600)),
        Entry(4, r(200, 0, 400, 1000)),
    ];
    let (kept, trace) = cull_trace(list, visible, 0, 0);
    assert_eq!(kept, vec![2, 3, 4]);
    assert_eq!(
        trace.covers,
        vec![(4, r(200, 0, 400, 1000)), (2, r(0, 0, 200, 1000))]
    );
}

#[test]
fn the_trace_names_the_covers_and_the_hidden_parts_clipped_to_the_region() {
    let visible = r(100, 100, 300, 160);
    let list = vec![
        Entry(1, r(0, 0, 1000, 1000)),
        Entry(2, r(0, 0, 200, 1000)),
        Entry(3, r(200, 0, 400, 1000)),
    ];
    let (kept, trace) = cull_trace(list, visible, 0, 0);
    assert_eq!(kept, vec![2, 3]);
    // Window 1 is hidden: its reach inside the region is the whole region.
    assert_eq!(trace.hidden, vec![visible]);
    assert!(trace.is_cover(2) && trace.is_cover(3) && !trace.is_cover(1));
    // Nothing culled: an empty trace, and no window is a cover.
    let list = vec![Entry(1, r(0, 0, 1000, 1000)), Entry(2, r(0, 0, 150, 1000))];
    let (kept, trace) = cull_trace(list, visible, 0, 0);
    assert_eq!(kept, vec![1, 2]);
    assert!(trace.is_empty() && trace.covers.is_empty());
}

#[test]
fn only_a_cover_with_another_frame_uncovers_what_it_hid() {
    let visible = r(100, 100, 300, 160);
    let list = vec![
        Entry(1, r(0, 0, 1000, 1000)),
        Entry(2, r(0, 0, 200, 1000)),
        Entry(3, r(200, 0, 400, 1000)),
        // Above the covers, off the region: kept, hides nothing there, no cover.
        Entry(4, r(700, 700, 800, 800)),
    ];
    let (_, trace) = cull_trace(list, visible, 0, 0);
    assert!(!trace.uncovered_by(2, r(0, 0, 200, 1000)), "same frame");
    assert!(trace.uncovered_by(2, r(1, 0, 201, 1000)), "moved");
    assert!(trace.uncovered_by(3, r(200, 0, 400, 900)), "resized");
    assert!(!trace.uncovered_by(4, r(0, 0, 10, 10)), "not a cover");
    assert!(
        !trace.uncovered_by(1, r(0, 0, 10, 10)),
        "culled, not a cover"
    );
}

#[test]
fn a_trace_merges_without_listing_a_cover_twice() {
    let mut a = CullTrace {
        covers: vec![(1, r(0, 0, 10, 10))],
        hidden: vec![r(0, 0, 5, 5)],
    };
    a.merge(CullTrace {
        covers: vec![(1, r(0, 0, 10, 10)), (2, r(5, 5, 20, 20))],
        hidden: vec![r(1, 1, 2, 2)],
    });
    assert_eq!(a.covers, vec![(1, r(0, 0, 10, 10)), (2, r(5, 5, 20, 20))]);
    assert_eq!(a.hidden.len(), 2);
}

#[test]
fn the_translucent_border_ring_keeps_what_shows_through_it() {
    let list = |second: Rect| {
        vec![
            Entry(1, r(0, 0, 1000, 1000)),
            Entry(2, r(0, 0, 200, 1000)),
            Entry(3, second),
        ]
    };
    let visible = r(190, 40, 210, 50);
    // Frames that touch at x = 200: the last column of 2 and the first of 3 are border, and 1 shows in them.
    let (kept, _) = cull_border(list(r(200, 0, 400, 1000)), visible, (0, 1), 0);
    assert_eq!(kept, vec![1, 2, 3]);
    // Without a border the same windows hide it.
    let (kept, _) = cull_border(list(r(200, 0, 400, 1000)), visible, (0, 0), 0);
    assert_eq!(kept, vec![2, 3]);
    // Overlapped by 4 px, the inside of one covers the border of the other.
    let (kept, _) = cull_border(list(r(196, 0, 400, 1000)), visible, (0, 1), 0);
    assert_eq!(kept, vec![2, 3]);
    // One window alone: a region that touches its frame edge is on the border; one a pixel in is not.
    let (kept, _) = cull_border(
        vec![
            Entry(1, r(-100, 0, 1000, 1000)),
            Entry(2, r(0, 0, 200, 1000)),
        ],
        r(0, 40, 10, 50),
        (0, 1),
        0,
    );
    assert_eq!(kept, vec![1, 2]);
    let (kept, _) = cull_border(
        vec![
            Entry(1, r(-100, 0, 1000, 1000)),
            Entry(2, r(0, 0, 200, 1000)),
        ],
        r(1, 40, 10, 50),
        (0, 1),
        0,
    );
    assert_eq!(kept, vec![2]);
    // The border cuts the corner squares: a corner of 8 with a border of 1 leaves a square of 7 open inside it.
    assert_eq!(
        shape_rects(&opaque(r(0, 0, 100, 50), 8, 1)),
        Some([r(8, 1, 92, 49), r(1, 8, 99, 42)])
    );
    // A window the border eats up hides nothing.
    assert_eq!(shape_rects(&opaque(r(0, 0, 2, 50), 0, 1)), None);
}
