use super::*;
#[test]
fn inner_half_is_centred() {
    let glass = Rect {
        x: 760,
        y: 460,
        w: 400,
        h: 160,
    };
    let r = inner_half(glass);
    assert_eq!((r.x, r.y, r.w, r.h), (860, 500, 200, 80));
}

#[test]
fn saturation_and_luma() {
    assert_eq!(saturation([0.0, 0.0, 0.0]), 0.0);
    assert_eq!(saturation([100.0, 100.0, 100.0]), 0.0);
    assert!((saturation([200.0, 100.0, 0.0]) - 1.0).abs() < 1e-12);
    assert!((saturation([200.0, 100.0, 100.0]) - 0.5).abs() < 1e-12);
    assert!((luma_rgb([255.0; 3]) - 255.0).abs() < 1e-9);
}
