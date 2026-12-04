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


mod adaptivity;
mod bands;
mod sweep;

pub use adaptivity::adaptivity;
pub use sweep::appearance_sweep;

use crate::{gpu::Rect, params::GlassParams};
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

#[cfg(test)]
mod tests {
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
}
