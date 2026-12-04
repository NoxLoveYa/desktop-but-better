//! Tests of the comparison arithmetic.

use super::*;

const W: usize = 64;
const H: usize = 24;

fn flat(v: u8) -> Vec<u8> {
    std::iter::repeat_n([v, v, v, 255u8], W * H).flatten().collect()
}

fn with_patch(base: &[u8], x0: usize, y0: usize, x1: usize, y1: usize, v: u8) -> Vec<u8> {
    let mut img = base.to_vec();
    for y in y0..y1 {
        for x in x0..x1 {
            img[(y * W + x) * 4..(y * W + x) * 4 + 3].fill(v);
        }
    }
    img
}

#[test]
fn identical_images_are_infinitely_alike_and_the_blur_of_a_flat_step_is_gentler() {
    let a = flat(100);
    assert_eq!(blurred_diff(&a, &a, W, H, 3.0), (f64::INFINITY, 0.0));
    // A 20-level step on a big enough patch: a sharp edge differs by 20, the blurred one by a
    // little less in the middle of the patch and not at all by more than 20.
    let b = with_patch(&a, 10, 4, 50, 20, 120);
    let (_, max) = blurred_diff(&a, &b, W, H, 3.0);
    assert!(max <= 20.0 + 1e-3 && max > 19.0, "{max}");
    // A single pixel is mostly blurred away.
    let c = with_patch(&a, 30, 10, 31, 11, 200);
    let (_, one) = blurred_diff(&a, &c, W, H, 3.0);
    assert!(one < 100.0 * 0.06 + 1.0, "{one}");
}

#[test]
fn blurring_the_difference_equals_the_difference_of_the_blurred_images() {
    // The shortcut is only right if the blur is linear: check it against a plain blur of both.
    fn blur_full(img: &[u8], sigma: f32) -> Vec<f32> {
        let k = kernel(sigma);
        let r = (k.len() / 2) as isize;
        let at = |x: isize, y: isize, c: usize| {
            let (x, y) = (x.clamp(0, W as isize - 1) as usize, y.clamp(0, H as isize - 1) as usize);
            f32::from(img[(y * W + x) * 4 + c])
        };
        let mut tmp = vec![0.0f32; W * H * 3];
        for y in 0..H {
            for x in 0..W {
                for c in 0..3 {
                    tmp[(y * W + x) * 3 + c] = k
                        .iter()
                        .enumerate()
                        .map(|(t, kv)| kv * at(x as isize + t as isize - r, y as isize, c))
                        .sum();
                }
            }
        }
        let mut out = vec![0.0f32; W * H * 3];
        for y in 0..H {
            for x in 0..W {
                for c in 0..3 {
                    out[(y * W + x) * 3 + c] = k
                        .iter()
                        .enumerate()
                        .map(|(t, kv)| {
                            let yy = (y as isize + t as isize - r).clamp(0, H as isize - 1) as usize;
                            kv * tmp[(yy * W + x) * 3 + c]
                        })
                        .sum();
                }
            }
        }
        out
    }
    // Patches at an edge of the image too: the clamped taps matter there.
    let a = with_patch(&with_patch(&flat(90), 0, 0, 12, 7, 200), 40, 15, 60, 24, 30);
    let b = with_patch(&with_patch(&flat(90), 0, 0, 15, 9, 150), 38, 12, 62, 24, 60);
    let sigma = 2.5;
    let (fa, fb) = (blur_full(&a, sigma), blur_full(&b, sigma));
    let max = fa.iter().zip(&fb).map(|(p, q)| (p - q).abs()).fold(0.0f32, f32::max);
    let sq: f64 = fa.iter().zip(&fb).map(|(p, q)| f64::from(p - q).powi(2)).sum();
    let want_db = 10.0 * (255.0f64 * 255.0 / (sq / (W * H * 3) as f64)).log10();
    let (db, got_max) = blurred_diff(&a, &b, W, H, sigma);
    assert!((got_max - max).abs() < 1e-2, "{got_max} against {max}");
    assert!((db - want_db).abs() < 1e-3, "{db} against {want_db}");
}

#[test]
fn the_anchor_of_a_shrinking_window_is_read_from_its_client_box() {
    // A 480 x 320 client at (640, 300) shrunk to 0.1 about (1390, 1392): a 48 x 32 box whose centre is
    // (1390 + 0.1 (880 - 1390), 1392 + 0.1 (460 - 1392)) = (1339, 1298.8). The frame is 200 x 100 at
    // (1250, 1250): x 65..113, y 33..65 (the box is painted on whole pixels, a quarter off).
    let (fw, fh) = (200usize, 100usize);
    let mut img = vec![255u8; fw * fh * 4];
    for y in 33..65 {
        for x in 65..113 {
            let i = (y * fw + x) * 4;
            img[i..i + 3].copy_from_slice(&[160, 100, 80]); // BGR of (80, 100, 160)
        }
    }
    let (s, px, py) = minimise_anchor(&img, fw, fh, (1250, 1250), (640, 300, 480, 320), [80, 100, 160]).expect("a box");
    assert!((s - 0.1).abs() < 1e-9);
    assert!((px - 1390.0).abs() < 2.0 && (py - 1392.0).abs() < 2.0, "({px}, {py})");
    // The same box with its top cut off by the frame (the frame starts at row 40, in the middle of
    // the box) still gives the anchor, from its bottom edge and its width.
    let cut_top = &img[(40 * fw * 4)..];
    let (s2, px2, py2) =
        minimise_anchor(cut_top, fw, fh - 40, (1250, 1290), (640, 300, 480, 320), [80, 100, 160]).expect("cut top");
    assert!((s2 - 0.1).abs() < 1e-9);
    assert!((px2 - 1390.0).abs() < 2.0 && (py2 - 1392.0).abs() < 2.0, "({px2}, {py2})");
    // A box whose side touches the frame's edge is cut off: nothing is claimed. Neither is a window
    // that has not shrunk yet, and an empty frame.
    let mut cut = img.clone();
    for y in 33..65 {
        for x in 0..65 {
            let i = (y * fw + x) * 4;
            cut[i..i + 3].copy_from_slice(&[160, 100, 80]);
        }
    }
    assert!(minimise_anchor(&cut, fw, fh, (1250, 1250), (640, 300, 480, 320), [80, 100, 160]).is_none());
    assert!(minimise_anchor(&vec![255u8; fw * fh * 4], fw, fh, (0, 0), (640, 300, 480, 320), [80, 100, 160]).is_none());
    assert!(minimise_anchor(&img, fw, fh, (1250, 1250), (640, 300, 4800, 3200), [80, 100, 160]).is_none());
}

#[test]
fn the_screen_state_is_its_last_frame_at_or_before_the_time() {
    let base = flat(10);
    let screen = vec![
        Timed { time: 100, bgra: flat(50) },
        Timed { time: 200, bgra: flat(60) },
    ];
    assert_eq!(state_at(&screen, &base, 50)[0], 10);
    assert_eq!(state_at(&screen, &base, 100)[0], 50);
    assert_eq!(state_at(&screen, &base, 199)[0], 50);
    assert_eq!(state_at(&screen, &base, 900)[0], 60);
    assert_eq!(state_at(&[], &base, 5)[0], 10);
}

#[test]
fn opacity_is_read_back_from_a_blend_over_any_backdrop() {
    let win = [204, 0, 0];
    // Over white, over a dark red-free backdrop and over a bar of the palette.
    for bg in [[255u8, 255, 255], [20, 30, 160], [0, 204, 80]] {
        for a in [0.0f32, 0.25, 0.5, 1.0] {
            let px: [u8; 3] = std::array::from_fn(|c| {
                (f32::from(bg[c]) + a * (f32::from(win[c]) - f32::from(bg[c]))).round() as u8
            });
            let got = opacity_estimate(px, bg, win).expect("distinct");
            assert!((got - a).abs() < 0.02, "{bg:?} {a}: {got}");
        }
    }
    // A backdrop that is nearly the window's colour cannot tell.
    assert!(opacity_estimate([200, 3, 3], [200, 10, 10], win).is_none());
}

#[test]
fn the_probe_is_a_pixel_the_window_covers_and_pop_is_how_much_more_the_mirror_shows() {
    let backdrop = flat(255);
    let red = [0u8, 0, 204]; // BGR
    let paint = |a: f32| {
        let mut img = backdrop.clone();
        for y in 4..20 {
            for x in 20..50 {
                let i = (y * W + x) * 4;
                for c in 0..3 {
                    img[i + c] = (255.0 + a * (f32::from(red[c]) - 255.0)).round() as u8;
                }
            }
        }
        img
    };
    let screen: Vec<Timed> = [0.2f32, 0.6, 1.0]
        .iter()
        .enumerate()
        .map(|(i, &a)| Timed { time: 1000 * (i as i64 + 1), bgra: paint(a) })
        .collect();
    let probe = choose_probe(&screen, backdrop.clone(), W, H, [204, 0, 0]).expect("a probe");
    assert!((20..50).contains(&probe.x) && (4..20).contains(&probe.y), "{} {}", probe.x, probe.y);
    // The mirror frame at t = 2000 shows the window at 0.6 (right) or at 1.0 (a pop: too much).
    let right = vec![Timed { time: 2000, bgra: paint(0.6) }];
    let too_much = vec![Timed { time: 2000, bgra: paint(1.0) }];
    let go = |mirror: &[Timed]| {
        compare(mirror, &screen, &backdrop, W, H, 500, 2.0, 0, -1e9, 1e9, Some(&probe))
    };
    let exact = go(&right);
    assert_eq!(exact.len(), 1);
    assert!(exact[0].pop.unwrap() <= 0.01, "{:?}", exact[0].pop);
    assert_eq!(exact[0].offset, 0);
    assert_eq!(exact[0].raw_max, 0);
    // 1.0 is what the screen shows from t = 3000, two periods (1000) after the frame: no state
    // within one period has it, so the mirror shows 0.4 more than the screen at its most opaque.
    let popped = go(&too_much);
    assert!(popped[0].pop.unwrap() > 0.15, "{:?}", popped[0].pop);
}

#[test]
fn a_mirror_frame_may_be_a_period_off_and_is_paired_with_the_closest_state() {
    let backdrop = flat(255);
    let screen = vec![
        Timed { time: 1000, bgra: flat(200) },
        Timed { time: 1500, bgra: flat(150) },
        Timed { time: 2000, bgra: flat(100) },
    ];
    // The mirror shows what the screen showed at 1500 but is stamped 2000 (a frame late).
    let mirror = vec![Timed { time: 2000, bgra: flat(150) }];
    let stats = compare(&mirror, &screen, &backdrop, W, H, 500, 2.0, 0, -1e9, 1e9, None);
    assert_eq!(stats.len(), 1);
    let s = &stats[0];
    assert_eq!(s.offset, -1);
    assert_eq!((s.raw_max, s.blur_max), (0, 0.0));
    // Held against its own time (no tolerance) it is 50 levels off.
    assert!((s.strict_blur_max - 50.0).abs() < 1e-3);
    // Frames outside the window of interest are left out.
    let none = compare(&mirror, &screen, &backdrop, W, H, 500, 2.0, 0, -1e9, 0.1, None);
    assert!(none.is_empty());
}

#[test]
fn the_call_phase_and_the_half_opacity_time_are_found_and_correlated() {
    // Frames every 500 (a period) from t = 1000; a call at 2100 is 100 after a frame boundary.
    let frames: Vec<Timed> = (0..6)
        .map(|i| Timed { time: 1000 + 500 * i, bgra: flat(255) })
        .collect();
    assert_eq!(call_phase_ms(&frames, 2100, 500), Some(0.01));
    assert_eq!(call_phase_ms(&frames, 800, 500), Some(0.03));
    assert_eq!(call_phase_ms(&[], 5, 500), None);
    // A window fading in over the frames (flat white backdrop, the window's colour at a = i / 5 over
    // all of the image): the change from the baseline is 0.4 at frame 2 (2.1 ms), 0.6 at frame 3 (3.1
    // ms) and 1.0 at the last; half way is 0.5, in the middle of those two: 2.6 ms.
    let baseline = flat(255);
    let faded: Vec<Timed> = (0..6)
        .map(|i| Timed { time: 1000 + 10_000 * i64::from(i), bgra: flat(255 - 40 * i as u8) })
        .collect();
    let t = half_change_ms(&faded, &baseline, 0).unwrap();
    assert!((t - 2.6).abs() < 0.05, "{t}");
    // Nothing changed: no half-way time.
    let still = vec![Timed { time: 1000, bgra: baseline.clone() }, Timed { time: 11_000, bgra: baseline.clone() }];
    assert!(half_change_ms(&still, &baseline, 0).is_none());
    // Correlation: a line, noise-free, and a cloud.
    let line: Vec<(f64, f64)> = (0..5).map(|i| (f64::from(i), 3.0 * f64::from(i) + 2.0)).collect();
    let (r, slope) = correlation(&line).unwrap();
    assert!((r - 1.0).abs() < 1e-9 && (slope - 3.0).abs() < 1e-9);
    assert!(correlation(&line[..2]).is_none());
    assert!(correlation(&[(1.0, 1.0), (1.0, 2.0), (1.0, 3.0)]).is_none());
}

#[test]
fn statistics_of_a_series() {
    assert_eq!(min_median_max(&[]), None);
    assert_eq!(min_median_max(&[5.0, 1.0, 3.0]), Some((1.0, 3.0, 5.0)));
    let (lo, mid, hi) = min_median_max(&[f64::INFINITY, 40.0, f64::INFINITY]).unwrap();
    assert_eq!((lo, mid, hi), (40.0, f64::INFINITY, f64::INFINITY));
    assert_eq!(db_text(f64::INFINITY), "inf");
    assert_eq!(db_text(41.26), "41.3");
}
