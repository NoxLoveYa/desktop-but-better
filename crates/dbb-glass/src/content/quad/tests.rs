use super::*;

#[test]
fn scissor_clips_to_destination() {
    let view = View {
        origin: [100, 50],
        size: [64, 32],
    };
    let b = |x, y, w, h| Rect { x, y, w, h };
    assert_eq!(view.scissor(b(100, 50, 64, 32)), Some([0, 0, 64, 32]));
    assert_eq!(view.scissor(b(90, 40, 20, 20)), Some([0, 0, 10, 10]));
    assert_eq!(view.scissor(b(150, 70, 100, 100)), Some([50, 20, 14, 12]));
    assert_eq!(view.scissor(b(164, 50, 10, 10)), None);
    assert_eq!(view.scissor(b(0, 0, 100, 100)), None);
    assert_eq!(view.scissor(b(110, 60, 0, 5)), None);
}

#[test]
fn quad_bounds_floor_and_ceil() {
    assert_eq!(
        quad_bounds([10.5, 3.0, 4.0, 2.25]),
        Rect {
            x: 10,
            y: 3,
            w: 5,
            h: 3
        }
    );
    assert_eq!(
        quad_bounds([-2.5, -0.5, 1.0, 1.0]),
        Rect {
            x: -3,
            y: -1,
            w: 2,
            h: 2
        }
    );
    // Same results for the RectF of the scene (10.25 + 20.5 = 30.75 -> 31).
    assert_eq!(
        quad_bounds([10.25, 5.0, 20.5, 3.0]),
        Rect {
            x: 10,
            y: 5,
            w: 21,
            h: 3
        }
    );
}

#[test]
fn quad_bounds_without_area_are_empty() {
    let empty = |rect: [f32; 4]| {
        let r = quad_bounds(rect);
        (r.w, r.h)
    };
    // Zero width or height, also at a fractional position (the old rule gave a column).
    assert_eq!(empty([10.5, 3.0, 0.0, 5.0]), (0, 0));
    assert_eq!(empty([10.0, 3.5, 5.0, 0.0]), (0, 0));
    // Negative size.
    assert_eq!(empty([10.0, 3.0, -4.0, 5.0]), (0, 0));
    assert_eq!(empty([-2.5, -0.5, 1.0, -4.0]), (0, 0));
    // NaN or infinity anywhere is empty, never a huge draw.
    for rect in [
        [f32::NAN, 0.0, 1.0, 1.0],
        [0.0, f32::NAN, 1.0, 1.0],
        [0.0, 0.0, f32::NAN, 1.0],
        [0.0, 0.0, 1.0, f32::NAN],
        [0.0, 0.0, f32::INFINITY, 1.0],
        [f32::NEG_INFINITY, 0.0, 1.0, 1.0],
    ] {
        assert_eq!(empty(rect), (0, 0), "{rect:?}");
        // And it packs to a zero size, so the shader draws nothing either.
        let q = QuadParams {
            rect,
            corner_radius_px: 0.0,
            fill: Fill::Solid([1.0; 4]),
            opacity: 1.0,
        };
        assert_eq!(q.pack(false)[0..4], [0.0; 4], "{rect:?}");
    }
    // A rect with area is not.
    assert_eq!(empty([10.5, 3.0, 0.01, 5.0]), (1, 5));
}

#[test]
fn quad_pack_layout() {
    let q = QuadParams {
        rect: [1.0, 2.0, 3.0, 4.0],
        corner_radius_px: 5.0,
        fill: Fill::Linear {
            from: [1.0, 0.5, 0.0, 0.5],
            to: [0.0, 0.0, 1.0, 1.0],
            start: [6.0, 7.0],
            end: [8.0, 9.0],
        },
        opacity: 2.0,
    };
    let p = q.pack(true);
    assert_eq!(&p[0..4], &[1.0, 2.0, 3.0, 4.0]);
    assert_eq!(&p[4..8], &[5.0, 1.0, 1.0, 0.0]);
    assert_eq!(&p[8..12], &[0.5, 0.25, 0.0, 0.5]);
    assert_eq!(&p[12..16], &[0.0, 0.0, 1.0, 1.0]);
    assert_eq!(&p[16..20], &[6.0, 7.0, 8.0, 9.0]);
    let s = QuadParams {
        fill: Fill::Solid([0.2, 0.4, 0.6, 1.0]),
        ..q
    }
    .pack(false);
    assert_eq!(&s[8..12], &s[12..16]);
    assert_eq!(&s[16..20], &[0.0; 4]);
    assert_eq!(s[6], 0.0);
}
