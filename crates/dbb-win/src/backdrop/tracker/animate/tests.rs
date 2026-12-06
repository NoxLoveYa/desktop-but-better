use super::*;

fn rect(l: i32, t: i32, r: i32, b: i32) -> Rect {
    Rect {
        left: l,
        top: t,
        right: r,
        bottom: b,
    }
}

#[test]
fn a_flight_to_a_point_ranges_over_the_window_and_the_point() {
    let r = rect(100, 100, 400, 300);
    assert_eq!(flight(r, (250.4, 200.0)), r);
    let f = flight(r, (-1126.2, 1391.7));
    assert_eq!((f.left, f.top, f.right, f.bottom), (-1127, 100, 400, 1393));
}

#[test]
fn the_fallback_button_is_the_top_edge_of_the_taskbar_of_the_window_s_monitor() {
    // The window is on a monitor of this desktop (or the nearest one): the point is on it, at
    // its bottom edge less the taskbar (48 px at 96 DPI, scaled by the window's DPI).
    let p = fallback_button(rect(100, 100, 400, 300), 1.0);
    let m = monitor_at(250, 200).expect("a monitor");
    assert_eq!(
        p,
        (
            m.x as f32 + m.w as f32 / 2.0,
            (m.y + m.h as i32) as f32 - 48.0
        )
    );
    let big = fallback_button(rect(100, 100, 400, 300), 2.0);
    assert_eq!(big.1, (m.y + m.h as i32) as f32 - 96.0);
}

#[test]
fn a_window_is_far_when_neither_its_old_nor_its_new_rectangle_nor_the_way_between_touches_the_region(
) {
    let clip = rect(0, 0, 100, 50);
    // Far to the right, with or without a previous place.
    assert!(far_from(rect(5_000, 0, 5_300, 300), None, &clip));
    assert!(far_from(
        rect(5_000, 0, 5_300, 300),
        Some(rect(4_000, 0, 4_300, 300)),
        &clip
    ));
    // It came from the region (a drag, a restore-down): the way between touches it.
    assert!(!far_from(
        rect(5_000, 0, 5_300, 300),
        Some(rect(10, 10, 200, 200)),
        &clip
    ));
    // Right now on it.
    assert!(!far_from(rect(50, 0, 300, 300), None, &clip));
    // Just past the widest shadow and the slack: far; one pixel less: not.
    let m = shadow_margin(WIDEST_SHADOW_DPI);
    let edge = 100 + m.left + 16;
    assert!(far_from(rect(edge, 0, edge + 200, 300), None, &clip));
    assert!(!far_from(rect(edge - 1, 0, edge + 199, 300), None, &clip));
}

#[test]
fn the_visible_frame_keeps_its_invisible_border_when_the_window_moves_and_resizes() {
    // 7 px of invisible border left, right and bottom.
    let before = rect(100, 100, 500, 400);
    let visible = rect(107, 100, 493, 393);
    assert_eq!(
        shift_visible(before, visible, rect(300, 50, 800, 450)),
        rect(307, 50, 793, 443)
    );
    assert_eq!(shift_visible(before, visible, before), visible);
}

#[test]
fn a_window_that_is_gone_has_a_dpi_scale_of_one() {
    assert_eq!(thumbs::dpi_scale(1), 1.0);
}
