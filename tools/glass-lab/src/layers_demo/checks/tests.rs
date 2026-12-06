use super::*;

fn rect(x: i32, y: i32, w: u32, h: u32) -> Rect {
    Rect { x, y, w, h }
}

#[test]
fn the_mask_covers_the_bounds_clipped_to_the_area() {
    let mask = coverage_mask(&[rect(-1, 1, 3, 2), rect(10, 10, 2, 2)], rect(0, 0, 4, 4));
    let want: Vec<bool> = (0..16)
        .map(|i| (i / 4 == 1 || i / 4 == 2) && i % 4 < 2)
        .collect();
    assert_eq!(mask, want);
}

#[test]
fn pixels_outside_the_bounds_are_counted() {
    let backdrop = vec![9u8; 4 * 4 * 4];
    let mut composite = backdrop.clone();
    composite[0] = 1; // pixel (0, 0), inside the bounds
    composite[(3 * 4 + 3) * 4 + 1] = 1; // pixel (3, 3), outside
    let canvas = rect(0, 0, 4, 4);
    let bounds = [rect(0, 0, 2, 2)];
    assert_eq!(
        composite_changed_outside(&composite, &backdrop, canvas, &bounds),
        1
    );

    let mut layer = vec![0u8; 4 * 4 * 4];
    layer[3] = 255;
    layer[(3 * 4 + 3) * 4 + 3] = 255;
    assert_eq!(layer_filled_outside(&layer, canvas, &bounds), 1);
}

#[test]
fn exact_pixels_use_canvas_coordinates() {
    // A 2x2 image whose top-left pixel sits at canvas (10, 20).
    let mut pixels = vec![0u8; 2 * 2 * 4];
    pixels[(2 + 1) * 4..][..4].copy_from_slice(&[1, 2, 3, 255]);
    let hit = Expect {
        x: 11,
        y: 21,
        rgba: [1, 2, 3, 255],
    };
    let miss = Expect {
        x: 10,
        y: 21,
        rgba: [1, 2, 3, 255],
    };
    assert_eq!(wrong_pixels(&pixels, [10, 20], 2, &[hit, miss]), 1);
}
