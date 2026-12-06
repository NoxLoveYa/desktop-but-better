use super::*;

fn rect(x: i32, y: i32, w: u32, h: u32) -> Rect {
    Rect { x, y, w, h }
}

#[test]
fn rect_helpers() {
    let a = rect(0, 0, 10, 10);
    assert_eq!(intersect(a, rect(5, 5, 10, 10)), Some(rect(5, 5, 5, 5)));
    assert_eq!(intersect(a, rect(10, 0, 5, 5)), None);
    assert_eq!(intersect(a, rect(0, 0, 0, 5)), None);
    assert_eq!(union(a, rect(20, -5, 5, 5)), rect(0, -5, 25, 15));
    assert_eq!(union(a, rect(50, 50, 0, 0)), a);
    assert_eq!(union(rect(7, 7, 0, 3), a), a);
    assert_eq!(grow(a, 3), rect(-3, -3, 16, 16));
    assert_eq!(clamp(rect(-5, -5, 20, 20), [12, 8]), rect(0, 0, 12, 8));
    assert_eq!(clamp(rect(100, 100, 5, 5), [12, 8]), rect(0, 0, 0, 0));
    // Large values do not overflow.
    let big = rect(i32::MAX - 1, 0, u32::MAX, 4);
    assert!(!intersects(big, a));
}

#[test]
fn pixel_bounds_of_float_rects() {
    let r = RectF {
        x: 10.25,
        y: 5.0,
        w: 20.5,
        h: 3.0,
    };
    assert_eq!(r.pixel_bounds(), rect(10, 5, 21, 3));
    // One rule with `quad_bounds`: no area is empty, at a fractional position too.
    for (x, w, h) in [(10.5, 0.0, 4.0), (-2.5, 1.0, -4.0), (3.0, -1.0, 2.0)] {
        let none = RectF { x, y: -0.5, w, h };
        assert!(is_empty(none.pixel_bounds()), "{none:?}");
    }
    let nan = RectF {
        x: f32::NAN,
        y: 0.0,
        w: 1.0,
        h: 1.0,
    };
    assert!(is_empty(nan.pixel_bounds()));
}
