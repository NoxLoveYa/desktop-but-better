//! Checks B and C of `docs/liquid-glass-look.md`.
//!
//! B (adaptivity): the default look on dark and light backdrops, light and dark scheme: the
//! mean luma (or lift, or saturation ratio) of the glass centre against a band.
//! C (appearance sweep): the blur at appearance 0, 0.5 and 1, as band-contrast ratios of the
//! glass against the same rows of the backdrop.
//!
//! Like check A, check B renders with `GlassParams::default()` (plus the scheme the row names),
//! whatever `--set` says, so it guards the default look. Check C starts from the params it is
//! given (the CLI's `--set` overrides, default otherwise) and sets the appearance per row, so
//! a retune can be tried with `--set` before it is made.

use std::{ops::Range, path::Path};

use crate::{
    backdrop::Backdrop,
    gpu::{Gpu, Rect},
    imageio::{save_png, Image},
    params::GlassParams,
    render::composite,
};

const LUMA: [f64; 3] = [0.2126, 0.7152, 0.0722];

fn luma_of(px: &[u8]) -> f64 {
    LUMA[0] * f64::from(px[0]) + LUMA[1] * f64::from(px[1]) + LUMA[2] * f64::from(px[2])
}

fn verdict(ok: bool) -> &'static str {
    if ok {
        "PASS"
    } else {
        "FAIL"
    }
}

/// The glass itself (without the draw margin) in a render whose draw rect is `rect`.
fn glass_rect(params: &GlassParams, rect: Rect) -> Rect {
    let margin = params.resolve().margin as i32;
    Rect {
        x: rect.x + margin,
        y: rect.y + margin,
        w: params.size_px[0] as u32,
        h: params.size_px[1] as u32,
    }
}

/// The inner half of the glass: the middle 50 % of its width and height.
fn inner_half(glass: Rect) -> Rect {
    Rect {
        x: glass.x + glass.w as i32 / 4,
        y: glass.y + glass.h as i32 / 4,
        w: glass.w / 2,
        h: glass.h / 2,
    }
}

/// Mean RGB (0..255) of `region` of an RGBA8 image `width` px wide.
fn mean_rgb(image: &[u8], width: u32, region: Rect) -> [f64; 3] {
    let mut sum = [0f64; 3];
    for y in region.y..region.y + region.h as i32 {
        for x in region.x..region.x + region.w as i32 {
            let i = ((y as u32 * width + x as u32) * 4) as usize;
            for (s, &v) in sum.iter_mut().zip(&image[i..i + 3]) {
                *s += f64::from(v);
            }
        }
    }
    let n = f64::from(region.w) * f64::from(region.h);
    sum.map(|s| s / n)
}

fn luma_rgb(rgb: [f64; 3]) -> f64 {
    LUMA[0] * rgb[0] + LUMA[1] * rgb[1] + LUMA[2] * rgb[2]
}

/// HSV saturation of a colour.
fn saturation(rgb: [f64; 3]) -> f64 {
    let max = rgb.iter().copied().fold(f64::MIN, f64::max);
    let min = rgb.iter().copied().fold(f64::MAX, f64::min);
    if max <= 0.0 {
        0.0
    } else {
        (max - min) / max
    }
}

/// What a check B row measures on the inner half of the glass.
#[derive(Clone, Copy, Debug)]
enum Measure {
    /// Mean luma of the glass, in levels.
    Luma,
    /// Mean luma of the glass minus the mean luma of the backdrop under it, in levels.
    Lift,
    /// Saturation of the mean glass colour over that of the backdrop's.
    SaturationRatio,
}

impl Measure {
    fn unit(self) -> &'static str {
        match self {
            Measure::Luma => "glass luma",
            Measure::Lift => "luma lift over backdrop",
            Measure::SaturationRatio => "saturation glass / backdrop",
        }
    }
}

/// One row of check B: a backdrop, a scheme (1 light, 0 dark), what to measure, and the band.
struct Case {
    backdrop: &'static str,
    scheme: f32,
    measure: Measure,
    lo: f64,
    hi: f64,
}

/// The bands of check B (docs/liquid-glass-look.md), appearance 0.5.
const ADAPTIVITY: [Case; 7] = [
    Case {
        backdrop: "flat-dark",
        scheme: 1.0,
        measure: Measure::Luma,
        lo: 50.0,
        hi: 80.0,
    },
    Case {
        backdrop: "flat-light",
        scheme: 1.0,
        measure: Measure::Luma,
        lo: 231.0,
        hi: 245.0,
    },
    Case {
        backdrop: "night",
        scheme: 1.0,
        measure: Measure::Lift,
        lo: 15.0,
        hi: 45.0,
    },
    Case {
        backdrop: "daylight",
        scheme: 1.0,
        measure: Measure::Lift,
        lo: 3.0,
        hi: 25.0,
    },
    Case {
        backdrop: "daylight",
        scheme: 1.0,
        measure: Measure::SaturationRatio,
        lo: 0.55,
        hi: 0.9,
    },
    Case {
        backdrop: "flat-light",
        scheme: 0.0,
        measure: Measure::Luma,
        lo: 195.0,
        hi: 225.0,
    },
    Case {
        backdrop: "flat-dark",
        scheme: 0.0,
        measure: Measure::Luma,
        lo: 28.0,
        hi: 45.0,
    },
];

/// Check B: renders the default glass at the centre of each named backdrop and prints one
/// PASS / FAIL row per `ADAPTIVITY` case. `backdrops` holds the backdrops with their textures;
/// a case whose backdrop is missing fails. Returns the number of failed rows.
pub fn adaptivity(gpu: &Gpu, backdrops: &[(&Backdrop, &wgpu::Texture)]) -> usize {
    println!("\n## Check B: adaptivity, default look (appearance 0.5), inner half of the glass\n");
    println!("| backdrop | scheme | measure | measured | band | result |");
    println!("|---|---|---|---|---|---|");
    let mut failed = 0;
    for case in &ADAPTIVITY {
        let scheme = if case.scheme >= 0.5 { "light" } else { "dark" };
        let Some((bd, texture)) = backdrops.iter().find(|(b, _)| b.name == case.backdrop) else {
            println!(
                "| {} | {scheme} | {} | missing | [{}, {}] | FAIL |",
                case.backdrop,
                case.measure.unit(),
                case.lo,
                case.hi
            );
            failed += 1;
            continue;
        };
        let params = GlassParams {
            scheme: case.scheme,
            ..GlassParams::default()
        };
        let centre = [(bd.w / 2) as i32, (bd.h / 2) as i32];
        let (image, rect) = composite(gpu, texture, centre, &params, None);
        let region = inner_half(glass_rect(&params, rect));
        let glass = mean_rgb(&image, bd.w, region);
        let behind = mean_rgb(&bd.rgba, bd.w, region);
        let measured = match case.measure {
            Measure::Luma => luma_rgb(glass),
            Measure::Lift => luma_rgb(glass) - luma_rgb(behind),
            Measure::SaturationRatio => saturation(glass) / saturation(behind),
        };
        let ok = (case.lo..=case.hi).contains(&measured);
        failed += usize::from(!ok);
        println!(
            "| {} | {scheme} | {} | {measured:.3} (backdrop luma {:.1}) | [{}, {}] | {} |",
            case.backdrop,
            case.measure.unit(),
            luma_rgb(behind),
            case.lo,
            case.hi,
            verdict(ok)
        );
    }
    println!(
        "Check B: {} of {} rows pass",
        ADAPTIVITY.len() - failed,
        ADAPTIVITY.len()
    );
    failed
}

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

/// Band of a contrast ratio, inclusive.
#[derive(Clone, Copy)]
struct Limit {
    lo: f64,
    hi: f64,
}

impl Limit {
    const fn at_least(lo: f64) -> Self {
        Self {
            lo,
            hi: f64::INFINITY,
        }
    }

    const fn at_most(hi: f64) -> Self {
        Self { lo: 0.0, hi }
    }

    const fn between(lo: f64, hi: f64) -> Self {
        Self { lo, hi }
    }

    fn contains(self, v: f64) -> bool {
        (self.lo..=self.hi).contains(&v)
    }

    fn text(self) -> String {
        if self.hi.is_infinite() {
            format!(">= {}", self.lo)
        } else if self.lo == 0.0 {
            format!("<= {}", self.hi)
        } else {
            format!("{} .. {}", self.lo, self.hi)
        }
    }
}

/// Check C bands per appearance: mid band (5..25 px) and coarse band (25..121 px) ratio of the
/// glass to the backdrop, and the output file stem.
const SWEEP: [(f32, &str, Limit, Limit); 3] = [
    (
        0.0,
        "appearance-0",
        Limit::at_least(0.55),
        Limit::at_least(0.6),
    ),
    (
        0.5,
        "appearance-50",
        Limit::between(0.2, 0.5),
        Limit::between(0.45, 0.9),
    ),
    (
        1.0,
        "appearance-100",
        Limit::at_most(0.12),
        Limit::at_most(0.3),
    ),
];

/// The mean luma over the measured band may differ by at most this between the three
/// appearances (the slider barely changes the mean), plus the shift an ideal blur at the
/// tinted end's sigma gives the same backdrop rows: a backdrop with a gradient or bright
/// content around the strip changes its mean under any blur, which is not a flaw of the look.
const MAX_MEAN_SPREAD: f64 = 10.0;

/// A ratio against a backdrop band whose standard deviation is below this many levels is not
/// measured: the backdrop band is at the 8-bit noise floor (or JPEG noise), so the ratio
/// compares rounding, not structure. The row prints `n/a` and counts neither way.
const MIN_BACKDROP_BAND_STD: f64 = 1.0;

/// Rows of the glass measured, counted from its top edge: above the lens band's fold and
/// below the hairline.
const BAND_ROWS: Range<i32> = 6..26;

/// Columns, counted from the left and right edge of the glass, where the measurement starts:
/// the corner's inset at the first measured row, plus the box121's half width and 3 px. Every
/// box window then lies inside the glass, so the glass boundary (a step of tens of levels
/// against the backdrop) does not count as coarse contrast. `row` is counted from the top.
fn straight_inset(radius: f32, row: i32) -> i32 {
    let up = radius - row as f32;
    let corner = if up > 0.0 {
        radius - (radius * radius - up * up).max(0.0).sqrt()
    } else {
        0.0
    };
    corner.ceil() as i32 + BAND_CONTEXT_HALF + 3
}

/// Half width of the widest box filter (121 px).
const BAND_CONTEXT_HALF: i32 = 60;

/// Context around the glass in the saved crops: more than the blur reach at appearance 1.
const CROP_MARGIN: i32 = 140;

/// Check C: for each backdrop, renders the default glass at appearance 0, 0.5 and 1, writes a
/// crop around the glass as `appearance-{0,50,100}.png` and the raw backdrop crop as
/// `appearance-backdrop.png` into `out/<backdrop>/`, and compares the band contrast of rows
/// `top + 6 .. top + 26` over the straight part of the glass (`straight_inset`) with the
/// backdrop. Rows whose backdrop band std is below `MIN_BACKDROP_BAND_STD` print `n/a` and are
/// not counted; the mean-luma spread limit is `MAX_MEAN_SPREAD` plus the shift of an ideal
/// Gaussian blur of the tinted end's sigma. Returns the number of failed rows.
pub fn appearance_sweep(
    gpu: &Gpu,
    backdrops: &[(&Backdrop, &wgpu::Texture)],
    base: &GlassParams,
    out: &Path,
) -> Result<usize, String> {
    println!(
        "\n## Check C: appearance sweep (rows top + 6 .. top + 26, straight part of the glass)\n"
    );
    println!("| backdrop | appearance | band | glass | backdrop | ratio | band | result |");
    println!("|---|---|---|---|---|---|---|---|");
    let mut failed = 0;
    let mut rows = 0;
    let mut not_measured = 0;
    let tinted_sigma = f64::from(
        GlassParams {
            appearance: 1.0,
            ..base.clone()
        }
        .resolve()
        .sigma_px,
    );
    for (bd, texture) in backdrops {
        let dir = out.join(bd.name);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let centre = [(bd.w / 2) as i32, (bd.h / 2) as i32];
        let glass = glass_rect(base, base.draw_rect(centre));
        let inset = straight_inset(base.corner_radius_px, BAND_ROWS.start);
        let xs = glass.x + inset..glass.x + glass.w as i32 - inset;
        let ys = glass.y + BAND_ROWS.start..glass.y + BAND_ROWS.end;
        let crop = Rect {
            x: glass.x - CROP_MARGIN,
            y: glass.y - CROP_MARGIN,
            w: glass.w + 2 * CROP_MARGIN as u32,
            h: glass.h + 2 * CROP_MARGIN as u32,
        };
        let save_crop = |name: &str, rgba: &[u8]| -> Result<(), String> {
            let image = Image {
                rgba: rgba.to_vec(),
                w: bd.w,
                h: bd.h,
            }
            .crop(crop);
            save_png(&dir.join(name), &image.rgba, image.w, image.h)
        };
        save_crop("appearance-backdrop.png", &bd.rgba)?;
        let reference = bands(&bd.rgba, bd.w, ys.clone(), xs.clone());

        let mut means = Vec::new();
        for (appearance, stem, mid_limit, coarse_limit) in SWEEP {
            let params = GlassParams {
                appearance,
                ..base.clone()
            };
            let (image, _) = composite(gpu, texture, centre, &params, None);
            save_crop(&format!("{stem}.png"), &image)?;
            let b = bands(&image, bd.w, ys.clone(), xs.clone());
            means.push(b.mean);
            for (name, got, want, limit) in [
                ("mid 5..25", b.mid, reference.mid, mid_limit),
                ("coarse 25..121", b.coarse, reference.coarse, coarse_limit),
            ] {
                let ratio = got / want;
                let result = if want < MIN_BACKDROP_BAND_STD {
                    not_measured += 1;
                    "n/a (backdrop band std < 1 level)".to_string()
                } else {
                    let ok = limit.contains(ratio);
                    failed += usize::from(!ok);
                    rows += 1;
                    verdict(ok).to_string()
                };
                println!(
                    "| {} | {appearance} | {name} | {got:.2} | {want:.2} | {ratio:.3} | {} | {result} |",
                    bd.name,
                    limit.text(),
                );
            }
        }
        let spread = means.iter().copied().fold(f64::MIN, f64::max)
            - means.iter().copied().fold(f64::MAX, f64::min);
        let blurred =
            blurred_mean_luma(&bd.rgba, [bd.w, bd.h], ys.clone(), xs.clone(), tinted_sigma);
        let shift = blurred - reference.mean;
        let max_spread = MAX_MEAN_SPREAD + shift.abs();
        let ok = spread <= max_spread;
        failed += usize::from(!ok);
        rows += 1;
        println!(
            "| {} | 0 / 0.5 / 1 | mean luma spread | {:.1} / {:.1} / {:.1} | {:.1} | {spread:.2} | <= {MAX_MEAN_SPREAD} + abs(ideal sigma {tinted_sigma} shift {shift:+.1}) = {max_spread:.1} | {} |",
            bd.name,
            means[0],
            means[1],
            means[2],
            reference.mean,
            verdict(ok)
        );
        println!(
            "wrote {}\\appearance-{{0,50,100,backdrop}}.png (crop origin {}, {}; {}x{})",
            dir.display(),
            crop.x,
            crop.y,
            crop.w,
            crop.h
        );
    }
    println!(
        "Check C: {} of {rows} measured rows pass, {not_measured} n/a",
        rows - failed
    );
    Ok(failed)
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
    fn limits_are_inclusive() {
        assert!(Limit::at_least(0.55).contains(0.55) && !Limit::at_least(0.55).contains(0.5));
        assert!(Limit::at_most(0.12).contains(0.0) && !Limit::at_most(0.12).contains(0.13));
        let band = Limit::between(0.2, 0.5);
        assert!(band.contains(0.2) && band.contains(0.5) && !band.contains(0.51));
        assert!(!Limit::at_least(0.6).contains(f64::NAN));
        assert_eq!(Limit::between(0.2, 0.5).text(), "0.2 .. 0.5");
    }

    #[test]
    fn saturation_and_luma() {
        assert_eq!(saturation([0.0, 0.0, 0.0]), 0.0);
        assert_eq!(saturation([100.0, 100.0, 100.0]), 0.0);
        assert!((saturation([200.0, 100.0, 0.0]) - 1.0).abs() < 1e-12);
        assert!((saturation([200.0, 100.0, 100.0]) - 0.5).abs() < 1e-12);
        assert!((luma_rgb([255.0; 3]) - 255.0).abs() < 1e-9);
    }

    #[test]
    fn straight_inset_keeps_the_box_inside_the_corner() {
        // r = 60, first row 6: the corner is 34 px in; plus 60 + 3.
        assert_eq!(straight_inset(60.0, 6), 34 + 63);
        // Below the corner arc only the box half width and the slack remain.
        assert_eq!(straight_inset(60.0, 60), 63);
        assert_eq!(straight_inset(0.0, 6), 63);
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
}
