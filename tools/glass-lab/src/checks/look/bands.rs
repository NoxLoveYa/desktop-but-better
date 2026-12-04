//! Band-contrast measurements of check C: luma by spatial frequency, and the ideal blur.

use std::ops::Range;

use super::luma_of;
/// Moving average over `n` (odd) samples, zero outside: numpy's `convolve(row, ones(n) / n,
/// "same")`.
fn box_filter(row: &[f64], n: usize) -> Vec<f64> {
    let m = n / 2;
    let mut prefix = vec![0.0; row.len() + 1];
    for (i, v) in row.iter().enumerate() {
        prefix[i + 1] = prefix[i] + v;
    }
    (0..row.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(m), (i + m + 1).min(row.len()));
            (prefix[b] - prefix[a]) / n as f64
        })
        .collect()
}

/// Luma contrast of a band of rows, by spatial frequency along x: standard deviation of the
/// difference of two box filters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bands {
    /// `L - box5`.
    pub fine: f64,
    /// `box5 - box25`: structure of 5 to 25 px.
    pub mid: f64,
    /// `box25 - box121`: structure of 25 to 121 px.
    pub coarse: f64,
    /// Standard deviation of `box121`.
    pub dc: f64,
    /// Mean luma.
    pub mean: f64,
}

/// Columns of context on each side of the measured columns, wide enough for the box121.
const BAND_CONTEXT: i32 = 80;

/// The measurement of `tools\bands.py`: luma of `rows` of an RGBA8 image `width` px wide,
/// filtered along each row over `xs` plus `BAND_CONTEXT` columns on each side (that margin is
/// dropped before the standard deviations, which are over all rows and columns of `xs`).
pub fn bands(image: &[u8], width: u32, rows: Range<i32>, xs: Range<i32>) -> Bands {
    let (first, last) = (xs.start - BAND_CONTEXT, xs.end + BAND_CONTEXT);
    assert!(
        first >= 0 && last <= width as i32,
        "band columns outside the image"
    );
    let keep = BAND_CONTEXT as usize..(xs.end - xs.start + BAND_CONTEXT) as usize;
    let (mut fine, mut mid, mut coarse, mut dc, mut luma) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for y in rows {
        let row: Vec<f64> = (first..last)
            .map(|x| luma_of(&image[((y as u32 * width + x as u32) * 4) as usize..]))
            .collect();
        let (b5, b25, b121) = (
            box_filter(&row, 5),
            box_filter(&row, 25),
            box_filter(&row, 121),
        );
        for i in keep.clone() {
            fine.push(row[i] - b5[i]);
            mid.push(b5[i] - b25[i]);
            coarse.push(b25[i] - b121[i]);
            dc.push(b121[i]);
            luma.push(row[i]);
        }
    }
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    let std = |v: &[f64]| {
        let m = mean(v);
        (v.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / v.len() as f64).sqrt()
    };
    Bands {
        fine: std(&fine),
        mid: std(&mid),
        coarse: std(&coarse),
        dc: std(&dc),
        mean: mean(&luma),
    }
}

/// Mean luma over `rows` x `xs` of an RGBA8 image after an ideal Gaussian blur (clamp-to-edge,
/// kernel out to 4 sigma) of `sigma` px, computed in f64 on the luma plane (the blur and the
/// luma weights are both linear, so this is the luma of the blurred image). Sigma 0 gives the
/// plain mean. This is what a perfect blur does to the mean of a strip: it pulls in whatever
/// lies outside the strip, so on a backdrop with a gradient or with bright content nearby the
/// mean moves, with no veil involved.
pub fn blurred_mean_luma(
    image: &[u8],
    size: [u32; 2],
    rows: Range<i32>,
    xs: Range<i32>,
    sigma: f64,
) -> f64 {
    let radius = if sigma > 0.0 {
        (4.0 * sigma).ceil() as i32
    } else {
        0
    };
    let [width, height] = size;
    let (nx, ny) = (
        (xs.end - xs.start) as usize,
        (rows.end - rows.start) as usize,
    );
    // Luma plane of the rows and columns the kernel reaches.
    let (px, py) = (nx + 2 * radius as usize, ny + 2 * radius as usize);
    let mut plane = Vec::with_capacity(px * py);
    for j in 0..py as i32 {
        let y = (rows.start - radius + j).clamp(0, height as i32 - 1) as u32;
        for i in 0..px as i32 {
            let x = (xs.start - radius + i).clamp(0, width as i32 - 1) as u32;
            plane.push(luma_of(&image[((y * width + x) * 4) as usize..]));
        }
    }
    let raw: Vec<f64> = if sigma > 0.0 {
        (0..=radius)
            .map(|i| (-f64::from(i * i) / (2.0 * sigma * sigma)).exp())
            .collect()
    } else {
        vec![1.0]
    };
    let total = raw[0] + 2.0 * raw[1..].iter().sum::<f64>();
    let weight = |i: i32| raw[i.unsigned_abs() as usize] / total;
    // Horizontal pass over every plane row, then vertical over the measured rows.
    let mut horizontal = vec![0.0; nx * py];
    for j in 0..py {
        for x in 0..nx {
            horizontal[j * nx + x] = (-radius..=radius)
                .map(|i| weight(i) * plane[j * px + (x as i32 + radius + i) as usize])
                .sum();
        }
    }
    let mut sum = 0.0;
    for y in 0..ny {
        for x in 0..nx {
            sum += (-radius..=radius)
                .map(|i| weight(i) * horizontal[(y as i32 + radius + i) as usize * nx + x])
                .sum::<f64>();
        }
    }
    sum / (nx * ny) as f64
}

#[cfg(test)]
mod tests {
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
}
