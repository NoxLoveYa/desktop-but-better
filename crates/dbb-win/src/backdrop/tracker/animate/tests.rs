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
fn a_window_that_is_gone_has_a_dpi_scale_of_zero_and_the_launch_uses_one() {
    assert_eq!(dpi_scale_of(1), 0.0);
}
