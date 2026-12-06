use super::*;

/// numpy `convolve(row, ones(n) / n, "same")` written out.
fn naive_box(row: &[f64], n: usize) -> Vec<f64> {
    let m = (n / 2) as i64;
    (0..row.len() as i64)
        .map(|i| {
            (i - m..=i + m)
                .filter(|&j| j >= 0 && (j as usize) < row.len())
                .map(|j| row[j as usize])
                .sum::<f64>()
                / n as f64
        })
        .collect()
}

fn rgba_from_luma_rows(rows: &[Vec<f64>]) -> (Vec<u8>, u32) {
    let width = rows[0].len();
    let mut out = Vec::new();
    for row in rows {
        for &v in row {
            out.extend_from_slice(&[v as u8, v as u8, v as u8, 255]);
        }
    }
    (out, width as u32)
}

#[test]
fn box_filter_matches_zero_padded_convolution() {
    let row: Vec<f64> = (0..300).map(|i| f64::from((i * 37 % 101) as u32)).collect();
    for n in [5, 25, 121] {
        let (a, b) = (box_filter(&row, n), naive_box(&row, n));
        for (x, y) in a.iter().zip(&b) {
            assert!((x - y).abs() < 1e-9, "n={n}: {x} vs {y}");
        }
    }
}

#[test]
fn flat_image_has_no_contrast() {
    let rows = vec![vec![100.0; 400]; 4];
    let (image, w) = rgba_from_luma_rows(&rows);
    let b = bands(&image, w, 0..4, 100..300);
    assert!(b.fine < 1e-9 && b.mid < 1e-9 && b.coarse < 1e-9 && b.dc < 1e-9);
    assert!((b.mean - 100.0).abs() < 1e-6);
}

#[test]
fn bands_split_by_period() {
    // A square wave of period 12 px (6 on, 6 off) sits in the mid band; one of period 80 px
    // in the coarse band.
    let wave = |period: usize| -> Vec<Vec<f64>> {
        vec![
            (0..600)
                .map(|x| if (x / (period / 2)).is_multiple_of(2) {
                    60.0
                } else {
                    160.0
                })
                .collect();
            3
        ]
    };
    let (image, w) = rgba_from_luma_rows(&wave(12));
    let mid = bands(&image, w, 0..3, 200..400);
    assert!(
        mid.mid > 2.0 * mid.coarse && mid.mid > 2.0 * mid.dc,
        "{mid:?}"
    );
    let (image, w) = rgba_from_luma_rows(&wave(80));
    let coarse = bands(&image, w, 0..3, 200..400);
    assert!(coarse.coarse > 2.0 * coarse.mid, "{coarse:?}");
    assert!((60.0..=160.0).contains(&coarse.mean), "{coarse:?}");
}

#[test]
fn identical_images_have_ratio_one() {
    let rows: Vec<Vec<f64>> = (0..3)
        .map(|y| {
            (0..400)
                .map(|x| f64::from(((x * 13 + y * 7) % 200) as u32))
                .collect()
        })
        .collect();
    let (image, w) = rgba_from_luma_rows(&rows);
    let (a, b) = (
        bands(&image, w, 0..3, 100..300),
        bands(&image, w, 0..3, 100..300),
    );
    assert_eq!(a, b);
    assert!(a.mid > 1.0 && (a.mid / b.mid - 1.0).abs() < 1e-12);
}

#[test]
fn blurred_mean_luma_pulls_in_the_outside() {
    // 200x40 image, dark (50) left of x = 100 and bright (200) right of it.
    let rows: Vec<Vec<f64>> = vec![
        (0..200)
            .map(|x| if x < 100 { 50.0 } else { 200.0 })
            .collect();
        40
    ];
    let (image, w) = rgba_from_luma_rows(&rows);
    let size = [w, 40];
    // Sigma 0 is the plain mean; a strip over the dark half stays 50.
    let flat = blurred_mean_luma(&image, size, 10..20, 10..60, 0.0);
    assert!((flat - 50.0).abs() < 1e-9, "{flat}");
    // A blur next to the step lifts the dark strip, and is symmetric around the step.
    let near = blurred_mean_luma(&image, size, 10..20, 70..100, 8.0);
    assert!(near > 55.0 && near < 125.0, "{near}");
    let (left, right) = (
        blurred_mean_luma(&image, size, 10..20, 90..100, 8.0),
        blurred_mean_luma(&image, size, 10..20, 100..110, 8.0),
    );
    assert!((left + right - 250.0).abs() < 1e-6, "{left} {right}");
    // A flat image does not move, and a blur keeps the total (clamp-to-edge, flat rows).
    let (flat_image, w) = rgba_from_luma_rows(&vec![vec![100.0; 300]; 40]);
    let m = blurred_mean_luma(&flat_image, [w, 40], 5..15, 100..200, 40.0);
    assert!((m - 100.0).abs() < 1e-6, "{m}");
}
