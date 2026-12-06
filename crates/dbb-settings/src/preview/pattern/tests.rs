use super::*;

const SIZE: [u32; 2] = [60, 30];
/// The pill's rectangle in the strip: 40 by 16 px at (10, 7), the corner radius is half its height.
const RECT: [u32; 4] = [10, 7, 40, 16];

fn flat(grey: u8) -> Vec<u8> {
    [grey, grey, grey, 255].repeat((SIZE[0] * SIZE[1]) as usize)
}

fn drawn(grey: u8, ppp: f32, light: bool) -> Vec<u8> {
    let mut px = flat(grey);
    apply(&mut px, SIZE, RECT, 8.0, ppp, light);
    px
}

fn at(px: &[u8], x: u32, y: u32) -> [u8; 4] {
    px[((y * SIZE[0] + x) * 4) as usize..][..4]
        .try_into()
        .unwrap()
}

#[test]
fn the_pattern_is_under_the_pill_and_nowhere_else() {
    let (base, px) = (flat(128), drawn(128, 1.0, false));
    let [x0, y0, w, h] = RECT;
    let mut inside_changed = 0;
    for y in 0..SIZE[1] {
        for x in 0..SIZE[0] {
            let in_rect = (x0..x0 + w).contains(&x) && (y0..y0 + h).contains(&y);
            if !in_rect {
                assert_eq!(
                    at(&px, x, y),
                    at(&base, x, y),
                    "({x}, {y}) is outside the pill"
                );
            } else if at(&px, x, y) != at(&base, x, y) {
                inside_changed += 1;
            }
        }
    }
    assert!(inside_changed > 100, "{inside_changed}");
    // The rectangle's corners are outside the rounded pill: the first line crossing there stays clean.
    assert_eq!(at(&px, x0, y0), at(&base, x0, y0));
    assert_eq!(
        at(&px, x0 + w - 1, y0 + h - 1),
        at(&base, x0 + w - 1, y0 + h - 1)
    );
    // Alpha is never touched.
    assert!(px.chunks(4).all(|p| p[3] == 255));
}

#[test]
fn the_lines_are_a_fine_grid_with_the_wallpaper_between() {
    let px = drawn(128, 1.0, false);
    let [x0, y0, ..] = RECT;
    // Mid-pill: a vertical line every 3 px, 1 px wide; a gap pixel is the wallpaper untouched.
    let (cx, cy) = (x0 + 19, y0 + 8);
    let (col, row) = ((cx - x0) % 3, (cy - y0) % 3);
    assert!(col != 0 && row != 0, "pick a gap pixel");
    assert_eq!(at(&px, cx, cy), [128, 128, 128, 255]);
    let line_x = cx - col; // a pixel on a vertical line
    assert_ne!(at(&px, line_x, cy), [128, 128, 128, 255]);
    assert_ne!(at(&px, line_x + 3, cy), [128, 128, 128, 255]);
}

#[test]
fn the_ink_is_light_on_dark_and_dark_on_light_with_a_strong_contrast() {
    let [x0, y0, ..] = RECT;
    let line = |px: &[u8]| at(px, x0 + 18, y0 + 6)[0]; // (18, 6) is on a horizontal line: 6 % 3 == 0
    let dark = line(&drawn(128, 1.0, false));
    let light = line(&drawn(128, 1.0, true));
    assert!(dark >= 128 + 100, "white ink on the dark scheme: {dark}");
    assert!(light <= 128 - 100, "black ink on the light scheme: {light}");
    // The wallpaper still shows through the ink: a red wallpaper stays red.
    let mut px = [200, 40, 40, 255].repeat((SIZE[0] * SIZE[1]) as usize);
    apply(&mut px, SIZE, RECT, 8.0, 1.0, true);
    let p = at(&px, x0 + 18, y0 + 6);
    assert!(p[0] > p[1] && p[0] > p[2], "{p:?}");
}

#[test]
fn the_pitch_scales_with_the_dpi() {
    assert_eq!(pitch(1.0), (3, 1));
    assert_eq!(pitch(1.5), (5, 1));
    assert_eq!(pitch(2.0), (6, 2));
    assert_eq!(pitch(0.1), (2, 1));
    // At 200 % the lines are 2 px wide and 6 px apart.
    let mut px = [128, 128, 128, 255].repeat(80 * 40);
    apply(&mut px, [80, 40], [0, 0, 80, 40], 0.0, 2.0, false);
    let row: Vec<bool> = (0..12).map(|x| px[(20 * 80 + x) * 4] != 128).collect();
    // y = 20 is a gap row (20 % 6 = 2 >= 2), so only the vertical lines show on it.
    assert_eq!(
        row,
        [true, true, false, false, false, false, true, true, false, false, false, false]
    );
}
