use super::*;

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

#[test]
fn circle_and_round_rect_distances() {
    let c = Shape::Circle {
        center: [5.0, 5.0],
        radius: 3.0,
    };
    assert!(near(c.distance([5.0, 5.0]), -3.0));
    assert!(near(c.distance([8.0, 5.0]), 0.0));
    assert!(near(c.distance([10.0, 5.0]), 2.0));
    let r = Shape::RoundRect {
        center: [0.0, 0.0],
        half: [4.0, 2.0],
        radius: 1.0,
    };
    assert!(near(r.distance([4.0, 0.0]), 0.0));
    assert!(near(r.distance([0.0, 0.0]), -2.0));
    // The corner is rounded: the box corner is outside by sqrt(2) - 1 along the diagonal.
    assert!(near(r.distance([4.0, 2.0]), 2.0f32.sqrt() - 1.0));
}

#[test]
fn line_has_round_caps() {
    let l = Shape::Line {
        a: [0.0, 0.0],
        b: [10.0, 0.0],
        half_width: 1.0,
    };
    assert!(near(l.distance([5.0, 0.0]), -1.0));
    assert!(near(l.distance([5.0, 1.0]), 0.0));
    assert!(near(l.distance([11.0, 0.0]), 0.0));
    assert!(near(l.distance([-3.0, 0.0]), 2.0));
}

#[test]
fn arc_covers_its_sweep_only() {
    // A quarter ring from 0 to 90 degrees (right to down).
    let a = Shape::Arc {
        center: [0.0, 0.0],
        radius: 10.0,
        half_width: 1.0,
        start_deg: 0.0,
        sweep_deg: 90.0,
    };
    assert!(a.distance([7.07, 7.07]) < -0.9); // on the ring at 45 degrees
    assert!(a.distance([-7.07, -7.07]) > 5.0); // the opposite side is empty
    assert!(near(a.distance([11.0, 0.0]), 0.0)); // the edge of the stroke at the start
    assert!(a.distance([10.0, -1.5]) > 0.0 && a.distance([10.0, -1.5]) < 1.0); // round cap
    let full = Shape::Arc {
        center: [0.0, 0.0],
        radius: 10.0,
        half_width: 1.0,
        start_deg: 0.0,
        sweep_deg: 360.0,
    };
    assert!(full.distance([-10.0, 0.0]) < -0.9);
}

#[test]
fn polygon_is_signed() {
    let tri = Shape::Polygon(vec![[0.0, 0.0], [10.0, 0.0], [0.0, 10.0]]);
    assert!(tri.distance([2.0, 2.0]) < 0.0);
    assert!(near(tri.distance([2.0, 2.0]), -2.0));
    assert!(near(tri.distance([-3.0, 0.0]), 3.0));
    assert!(tri.distance([9.0, 9.0]) > 0.0);
}
