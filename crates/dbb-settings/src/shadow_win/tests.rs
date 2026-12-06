use super::*;

const W: u32 = 300;
const H: u32 = 200;
const PAD: u32 = 24;
const REACH: f32 = 22.0;
const STRENGTH: f32 = 0.5;

fn bitmap() -> (Vec<u8>, usize) {
    let bw = (W + 2 * PAD) as usize;
    let mut buf = vec![0u8; bw * (H + 2 * PAD) as usize * 4];
    render_into(&mut buf, W, H, PAD, 14.0, REACH, STRENGTH);
    (buf, bw)
}

fn alpha(buf: &[u8], bw: usize, x: u32, y: u32) -> u8 {
    buf[(y as usize * bw + x as usize) * 4 + 3]
}

#[test]
fn the_margin_follows_the_scale_and_the_window_rect_grows_by_it_on_every_side() {
    assert_eq!(pad_px(1.0), 24);
    assert_eq!(pad_px(1.5), 36);
    assert_eq!(pad_px(2.0), 48);
    assert_eq!(outer_rect(100, 50, 880, 640, 24), (76, 26, 928, 688));
    assert_eq!(outer_rect(-2500, 40, 880, 640, 36), (-2536, 4, 952, 712));
}

#[test]
fn a_window_that_touches_the_work_area_has_no_shadow() {
    let work = RECT {
        left: 0,
        top: 0,
        right: 2560,
        bottom: 1400,
    };
    let at = |left, top, right, bottom| {
        touches_work_area(
            &RECT {
                left,
                top,
                right,
                bottom,
            },
            &work,
        )
    };
    // Floating: clear of every edge.
    assert!(!at(200, 100, 1080, 740));
    // Snapped to a half, a quarter, or the top; maximised; flush with the bottom.
    assert!(at(0, 0, 1280, 1400));
    assert!(at(1280, 700, 2560, 1400));
    assert!(at(100, 0, 900, 600));
    assert!(at(0, 0, 2560, 1400));
    assert!(at(100, 700, 900, 1400));
    // One pixel off an edge still has its shadow; a work area that does not start at the origin counts from its own.
    assert!(!at(1, 1, 2559, 1399));
    let second = RECT {
        left: -2560,
        top: 0,
        right: 0,
        bottom: 1400,
    };
    assert!(touches_work_area(
        &RECT {
            left: -2560,
            top: 100,
            right: -1700,
            bottom: 700
        },
        &second
    ));
    assert!(!touches_work_area(
        &RECT {
            left: -2000,
            top: 100,
            right: -1200,
            bottom: 700
        },
        &second
    ));
}

#[test]
fn the_shadow_is_black_clear_inside_and_at_the_far_edge_and_lighter_on_top() {
    let (buf, bw) = bitmap();
    // Premultiplied black: only the alpha byte is ever set.
    assert!(buf.as_chunks::<4>().0.iter().all(|p| p[..3] == [0, 0, 0]));
    let (cx, cy) = (PAD + W / 2, PAD + H / 2);
    // The glass area is clear (the glass window shows there).
    assert_eq!(alpha(&buf, bw, cx, cy), 0);
    assert_eq!(alpha(&buf, bw, cx, PAD + 2), 0);
    assert_eq!(alpha(&buf, bw, PAD + 20, PAD + H - 2), 0);
    // The outermost pixels are clear: the shadow fades out inside its window.
    let (last_x, last_y) = (W + 2 * PAD - 1, H + 2 * PAD - 1);
    for x in 0..=last_x {
        assert_eq!(alpha(&buf, bw, x, 0), 0);
        assert_eq!(alpha(&buf, bw, x, last_y), 0);
    }
    for y in 0..=last_y {
        assert_eq!(alpha(&buf, bw, 0, y), 0);
        assert_eq!(alpha(&buf, bw, last_x, y), 0);
    }
    // Just outside the bottom edge it is at the strength; just outside the top edge it is the lighter share.
    let bottom = alpha(&buf, bw, cx, PAD + H);
    let top = alpha(&buf, bw, cx, PAD - 1);
    let full = (STRENGTH * 255.0) as u8;
    assert!(
        bottom >= full - 12 && bottom <= full,
        "bottom {bottom} vs {full}"
    );
    assert!(
        top < bottom && top > bottom / 3,
        "top {top}, bottom {bottom}"
    );
    // It falls off with the distance.
    let column: Vec<u8> = (PAD + H..PAD + H + PAD)
        .map(|y| alpha(&buf, bw, cx, y))
        .collect();
    assert!(column.windows(2).all(|p| p[0] >= p[1]), "{column:?}");
    assert!(column[0] > column[10] && column[10] > 0, "{column:?}");
}

#[test]
fn the_shadow_is_the_same_left_and_right_and_wraps_the_corners() {
    let (buf, bw) = bitmap();
    let cy = PAD + H / 2;
    let left = alpha(&buf, bw, PAD - 4, cy);
    let right = alpha(&buf, bw, PAD + W + 3, cy);
    assert!(left > 0 && left.abs_diff(right) <= 2, "{left} {right}");
    // Outside a rounded corner, a little way out along the diagonal.
    assert!(alpha(&buf, bw, PAD - 6, PAD + H + 6) > 0);
    // No seams: every pixel from the edge of the body out to 10 px is lit all the way round (the corners included).
    for y in PAD - 10..PAD + H + 10 {
        for x in PAD - 10..PAD + W + 10 {
            let inside_body = (PAD..PAD + W).contains(&x) && (PAD..PAD + H).contains(&y);
            // Inside a corner's arc (with a pixel to spare for where the polygon meets it).
            let near_corner = {
                let (xc, yc) = (x as f32 + 0.5, y as f32 + 0.5);
                let dx = ((PAD + 14) as f32 - xc).max(xc - (PAD + W - 14) as f32);
                let dy = ((PAD + 14) as f32 - yc).max(yc - (PAD + H - 14) as f32);
                dx > 0.0 && dy > 0.0 && dx.hypot(dy) <= 15.0
            };
            if !inside_body && !near_corner {
                assert!(alpha(&buf, bw, x, y) > 0, "gap at {x},{y}");
            }
        }
    }
}
