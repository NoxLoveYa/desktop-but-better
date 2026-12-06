use super::*;

const DOCK: Shape = Shape {
    half_w: 200.0,
    half_h: 80.0,
    radius: 60.0,
};

#[test]
fn sdf_is_signed_and_exact_on_the_straight_parts() {
    assert!((DOCK.sdf(0.0, 0.0) + 80.0).abs() < 1e-4);
    assert!(DOCK.sdf(200.0, 0.0).abs() < 1e-4);
    assert!((DOCK.sdf(210.0, 0.0) - 10.0).abs() < 1e-4);
    assert!((DOCK.sdf(0.0, -90.0) - 10.0).abs() < 1e-4);
}

#[test]
fn corners_are_cut_off() {
    // The bounding-box corner is outside a rounded box; the arc centre is well inside.
    assert!(DOCK.sdf(199.0, 79.0) > 0.0);
    assert!(DOCK.sdf(140.0, 20.0) < 0.0);
    // On the arc at 45 degrees from its centre (140, 20): 60 px away.
    let d = 60.0 / 2.0f32.sqrt();
    assert!(DOCK.sdf(140.0 + d, 20.0 + d).abs() < 1e-3);
}

#[test]
fn an_oversized_radius_makes_a_pill() {
    let pill = Shape {
        radius: 1000.0,
        ..DOCK
    };
    assert!(pill.sdf(200.0, 0.0).abs() < 1e-4);
    assert!(pill.sdf(0.0, 80.0).abs() < 1e-4);
}

#[test]
fn pixels_of_a_window_with_a_stage_frame() {
    // 400x160 glass in a 536x296 window (68 px frame).
    let (w, h) = (536, 296);
    assert!(DOCK.contains_pixel(268, 148, w, h));
    // Frame pixels do not belong to the glass.
    assert!(!DOCK.contains_pixel(0, 0, w, h));
    assert!(!DOCK.contains_pixel(60, 148, w, h));
    assert!(!DOCK.contains_pixel(268, 60, w, h));
    // First and last glass columns on the middle row.
    assert!(DOCK.contains_pixel(68, 148, w, h));
    assert!(DOCK.contains_pixel(467, 148, w, h));
    assert!(!DOCK.contains_pixel(66, 148, w, h));
    assert!(!DOCK.contains_pixel(469, 148, w, h));
    // The corner of the glass's bounding box is cut away.
    assert!(!DOCK.contains_pixel(68, 68, w, h));
}
