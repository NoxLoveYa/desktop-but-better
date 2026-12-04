//! Check C: the blur at appearance 0, 0.5 and 1, as band-contrast ratios.

use std::{ops::Range, path::Path};

use super::{
    bands::{bands, blurred_mean_luma},
    glass_rect, verdict,
};
use crate::{
    backdrop::Backdrop,
    gpu::{Gpu, Rect},
    imageio::{save_png, Image},
    params::GlassParams,
    render::composite,
};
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
    fn straight_inset_keeps_the_box_inside_the_corner() {
        // r = 60, first row 6: the corner is 34 px in; plus 60 + 3.
        assert_eq!(straight_inset(60.0, 6), 34 + 63);
        // Below the corner arc only the box half width and the slack remain.
        assert_eq!(straight_inset(60.0, 60), 63);
        assert_eq!(straight_inset(0.0, 6), 63);
    }
}
