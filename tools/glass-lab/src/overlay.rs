//! `--overlay`: the overlay-only glass (`GlassParams::overlay`, "Default mode (option B)" of
//! `docs/liquid-glass-look.md`) against the shader's own Layer output, and the doc's acceptance.
//!
//! Setup, per scheme (light and dark, appearance as `--set` gives it): the desktop is a flat
//! grey and the window's body is what DWM would draw, a flat grey of the body `b0` of the
//! scheme (`Resolved::overlay_body`) clipped to the glass shape. The **reference** is the
//! shader's Layer output over a flat backdrop that makes its own body equal to that DWM body,
//! composited over the desktop. The **overlay** is the overlay layer composited over the DWM
//! window. Both end as 8-bit images and are compared per region of the glass:
//!
//! | region | where | band |
//! |---|---|---|
//! | outside | `sdf >= 1` px | 0 levels |
//! | sides | inside, 1 to 20 px deep, vertical straight edge | [`SIDES_MAX`] |
//! | hairlines | inside, 1 to 20 px deep, top and bottom straight edge | [`HAIRLINE_MAX`] |
//! | corners | inside, 1 to 20 px deep, the arcs | [`HAIRLINE_MAX`] |
//!
//! The edge ring (`|sdf| < 1`, where the silhouette is anti-aliased and DWM's own clip is
//! unknown) is printed, not gated. Then the DWM body moves away from `b0` (`+-0.2`, `+-0.4`,
//! where the veil can make such a body): the sides and outside stay exact, the lit edges are
//! off by `(b - b0) * (dark - alpha)`: at most 22 levels at 0.4 on the straight edges (the
//! doc), and up to `0.5 * 255 * |b - b0|` on the arcs (`band_of`).

use std::path::Path;

use dbb_glass::{GlassParams, Gpu, Rect, Shape};

use crate::{
    imageio::{self, Image},
    render,
};

const W: u32 = 640;
const H: u32 = 360;
const CENTRE: [i32; 2] = [(W / 2) as i32, (H / 2) as i32];
/// Grey of the desktop around the window, 8-bit.
const DESKTOP: u8 = 153;
/// How deep inside the silhouette the regions reach, px: the dark line, the hairline and the
/// glow (5.6 px wide) are all inside it.
const DEPTH_PX: f32 = 20.0;
/// Sides and outside: 0 in the doc. The overlay stores its alpha in 8 bits, so the dark line
/// is off by up to half an alpha level times the body (0.5 * 0.46 = 0.23 level before rounding),
/// which flips the rounded result by one level on some pixels.
const SIDES_MAX: u8 = 1;
/// Hairlines and glow over `b0`: the doc's 2 levels.
const HAIRLINE_MAX: u8 = 2;
/// Levels of error per unit of body distance from `b0`: 22 levels at 0.4 on the hairlines
/// (the doc), `0.5 * 255` on the arcs (see `band_of`).
const HAIRLINE_PER_OFF: f32 = 55.0;
const CORNER_PER_OFF: f32 = 127.5;
/// Body offsets from `b0` of the second table.
const OFFSETS: [f32; 4] = [-0.4, -0.2, 0.2, 0.4];
const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Region {
    Outside,
    Edge,
    Sides,
    Hairlines,
    Corners,
    Deep,
}

const GATED: [(Region, &str); 4] = [
    (Region::Outside, "outside"),
    (Region::Sides, "sides"),
    (Region::Hairlines, "hairlines"),
    (Region::Corners, "corners"),
];

/// Which part of the glass the pixel at offset `(dx, dy)` from its centre belongs to.
fn classify(shape: &Shape, dx: f32, dy: f32) -> Region {
    let s = shape.sdf(dx, dy);
    if s >= 1.0 {
        return Region::Outside;
    }
    if s > -1.0 {
        return Region::Edge;
    }
    if s < -DEPTH_PX {
        return Region::Deep;
    }
    let radius = shape.radius.clamp(0.0, shape.half_w.min(shape.half_h));
    if dy.abs() <= shape.half_h - radius {
        Region::Sides
    } else if dx.abs() <= shape.half_w - radius {
        Region::Hairlines
    } else {
        Region::Corners
    }
}

#[derive(Clone, Copy, Default)]
struct Stats {
    n: u64,
    sum: u64,
    max: u8,
}

impl Stats {
    fn add(&mut self, d: u8) {
        self.n += 1;
        self.sum += u64::from(d);
        self.max = self.max.max(d);
    }

    fn mean(&self) -> f64 {
        if self.n == 0 {
            0.0
        } else {
            self.sum as f64 / self.n as f64
        }
    }
}

/// The body DWM draws over a flat backdrop of grey `g`, 0..1, as the shader's veil makes it
/// (saturation 1, grey input): `mix(g, saturate(base + slope * g), amount)` per channel.
fn body_of(params: &GlassParams, g: f32) -> [f32; 3] {
    let r = params.resolve();
    [0, 1, 2].map(|c| {
        let veil = (r.veil_base_rgb[c] + r.veil_slope * g).clamp(0.0, 1.0);
        g + (veil - g) * r.veil_amount
    })
}

fn luma(rgb: [f32; 3]) -> f32 {
    (0..3).map(|c| LUMA[c] * rgb[c]).sum()
}

/// The backdrop grey (0..1) whose body has luma `target`, `None` when no grey gives it.
fn grey_for_body(params: &GlassParams, target: f32) -> Option<f32> {
    let at = |g: f32| luma(body_of(params, g));
    if target < at(0.0) || target > at(1.0) {
        return None;
    }
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..30 {
        let mid = (lo + hi) / 2.0;
        if at(mid) < target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some((lo + hi) / 2.0)
}

fn flat(rgb: [u8; 3]) -> Vec<u8> {
    [rgb[0], rgb[1], rgb[2], 255].repeat((W * H) as usize)
}

/// The window as DWM draws it: the desktop with `body` inside the glass shape, blended by
/// the silhouette's anti-aliased coverage.
fn dwm_window(shape: &Shape, rect: Rect, body: [u8; 3]) -> Vec<u8> {
    let mut image = flat([DESKTOP; 3]);
    for y in 0..rect.h {
        for x in 0..rect.w {
            let (dx, dy) = pixel_offset(rect, x, y);
            let coverage = (0.5 - shape.sdf(dx, dy)).clamp(0.0, 1.0);
            let i = (((rect.y as u32 + y) * W + rect.x as u32 + x) * 4) as usize;
            for c in 0..3 {
                let v = f32::from(DESKTOP) + (f32::from(body[c]) - f32::from(DESKTOP)) * coverage;
                image[i + c] = v.round() as u8;
            }
        }
    }
    image
}

/// Offset of the centre of pixel `(x, y)` of the draw rect from the glass centre.
fn pixel_offset(rect: Rect, x: u32, y: u32) -> (f32, f32) {
    (
        x as f32 + 0.5 - rect.w as f32 / 2.0,
        y as f32 + 0.5 - rect.h as f32 / 2.0,
    )
}

/// The two final images of one case, and the error of the overlay by region.
struct Case {
    reference: Vec<u8>,
    overlay: Vec<u8>,
    regions: Vec<(Region, Stats)>,
}

impl Case {
    fn stats(&self, region: Region) -> Stats {
        self.regions
            .iter()
            .find(|(r, _)| *r == region)
            .map_or_else(Stats::default, |(_, s)| *s)
    }
}

/// Renders the shader over a flat backdrop of grey `g` (reference) and the overlay layer over
/// the DWM window of the same body, and compares them per region.
fn run_case(gpu: &Gpu, params: &GlassParams, overlay_layer: &[u8], rect: Rect, g: f32) -> Case {
    let g8 = (g * 255.0).round() as u8;
    let backdrop = gpu.upload_rgba8("overlay reference backdrop", &flat([g8; 3]), W, H);
    // The overlay cannot see the backdrop, so it has no shadow light cut; the reference has
    // none either (over a bright body it would read the luma of `g`).
    let reference_params = GlassParams {
        overlay: false,
        shadow_light_cut: 0.0,
        ..params.clone()
    };
    let (layer, layer_rect) = render::layer(gpu, &backdrop, CENTRE, &reference_params);
    assert_eq!(layer_rect, rect);
    let reference = render::over_on_cpu(&layer, &flat([DESKTOP; 3]), W, rect);

    let shape = Shape::from_params(params);
    let body = body_of(params, f32::from(g8) / 255.0).map(|c| (c * 255.0).round() as u8);
    let overlay = render::over_on_cpu(overlay_layer, &dwm_window(&shape, rect, body), W, rect);

    let mut regions: Vec<(Region, Stats)> = [
        Region::Outside,
        Region::Edge,
        Region::Sides,
        Region::Hairlines,
        Region::Corners,
        Region::Deep,
    ]
    .map(|r| (r, Stats::default()))
    .to_vec();
    for y in 0..rect.h {
        for x in 0..rect.w {
            let (dx, dy) = pixel_offset(rect, x, y);
            let region = classify(&shape, dx, dy);
            let i = (((rect.y as u32 + y) * W + rect.x as u32 + x) * 4) as usize;
            let stats = &mut regions
                .iter_mut()
                .find(|(r, _)| *r == region)
                .expect("every region is listed")
                .1;
            for c in 0..3 {
                stats.add(reference[i + c].abs_diff(overlay[i + c]));
            }
        }
    }
    Case {
        reference,
        overlay,
        regions,
    }
}

fn verdict(max: usize, band: usize, failed: &mut usize) -> &'static str {
    if max <= band {
        "PASS"
    } else {
        *failed += 1;
        "FAIL"
    }
}

/// Largest accepted difference in levels in `region` when the DWM body is `off` (0..1 of
/// full scale) away from `b0`. Over `b0` itself it is the doc's 2 levels on the lit edges.
/// Away from it the error is `off * (dark - alpha)`: on the hairlines the doc gives 22 levels at
/// 0.4 ([`HAIRLINE_PER_OFF`] per unit); on the arcs, where the overlay is often the black layer
/// whose alpha is `dark - L / b0`, `dark - alpha` reaches `dark` (0.5), so [`CORNER_PER_OFF`]
/// = 0.5 * 255 per unit. Plus 2 levels of rounding.
fn band_of(region: Region, off: f32) -> u8 {
    let away = |per_off: f32| {
        if off < 0.01 {
            HAIRLINE_MAX
        } else {
            (per_off * off).ceil() as u8 + HAIRLINE_MAX
        }
    };
    match region {
        Region::Outside => 0,
        Region::Sides => SIDES_MAX,
        Region::Hairlines => away(HAIRLINE_PER_OFF),
        _ => away(CORNER_PER_OFF),
    }
}

fn print_rows(case: &Case, tag: &str, off: f32, failed: &mut usize) {
    for (region, name) in GATED {
        let s = case.stats(region);
        let band = band_of(region, off);
        println!(
            "{tag:<24} {name:<10} {:>6} px  max {:>2}  mean {:.3}  band <= {band:<2}  {}",
            s.n / 3,
            s.max,
            s.mean(),
            verdict(s.max.into(), band.into(), failed)
        );
    }
}

/// The layer as straight alpha PNG, and the two finals and their 16x difference, cropped to
/// the draw rect.
fn save_case(
    dir: &Path,
    scheme: &str,
    layer: &[u8],
    case: &Case,
    rect: Rect,
) -> Result<(), String> {
    let crop = |rgba: &[u8]| {
        Image {
            rgba: rgba.to_vec(),
            w: W,
            h: H,
        }
        .crop(rect)
    };
    imageio::save_png(
        &dir.join(format!("{scheme}-overlay-layer.png")),
        &imageio::unpremultiply(layer),
        rect.w,
        rect.h,
    )?;
    let (reference, overlay) = (crop(&case.reference), crop(&case.overlay));
    let diff: Vec<u8> = reference
        .rgba
        .iter()
        .zip(&overlay.rgba)
        .enumerate()
        .map(|(i, (a, b))| {
            if i % 4 == 3 {
                255
            } else {
                a.abs_diff(*b).saturating_mul(16)
            }
        })
        .collect();
    for (name, rgba) in [
        ("reference", &reference.rgba),
        ("overlay", &overlay.rgba),
        ("diff-x16", &diff),
    ] {
        imageio::save_png(
            &dir.join(format!("{scheme}-{name}.png")),
            rgba,
            reference.w,
            reference.h,
        )?;
    }
    Ok(())
}

/// Runs the overlay acceptance on both schemes. Returns the number of FAILED rows.
pub fn run(gpu: &Gpu, params: &GlassParams, out: &Path) -> Result<usize, String> {
    let dir = out.join("overlay");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut failed = 0;
    println!("\n# overlay glass against the shader's Layer output (canvas {W}x{H}, desktop grey {DESKTOP})");
    for (scheme_name, scheme) in [("light", 1.0), ("dark", 0.0)] {
        let overlay_params = GlassParams {
            overlay: true,
            scheme,
            ..params.clone()
        };
        let resolved = overlay_params.resolve();
        let b0 = resolved.overlay_body;
        let backdrop = gpu.upload_rgba8("overlay backdrop", &flat([0; 3]), W, H);
        let (layer, rect) = render::layer(gpu, &backdrop, CENTRE, &overlay_params);
        let stats = render::layer_stats(&layer);
        println!(
            "\n{scheme_name} scheme: b0 = {b0:.4} ({:.1} levels), appearance {}, draw rect {}x{}",
            b0 * 255.0,
            overlay_params.appearance,
            rect.w,
            rect.h
        );
        for (what, n) in [
            ("rgb > alpha", stats.invalid_premultiplied),
            ("dirty transparent", stats.dirty_transparent),
        ] {
            println!(
                "{scheme_name:<24} layer {what:<18} {n:>6} px  {}",
                verdict(n, 0, &mut failed)
            );
        }

        let g0 = grey_for_body(&overlay_params, b0).ok_or("b0 is not a body of the veil")?;
        let base = run_case(gpu, &overlay_params, &layer, rect, g0);
        print_rows(&base, &format!("{scheme_name} body b0"), 0.0, &mut failed);
        let edge = base.stats(Region::Edge);
        println!(
            "{:<24} {:<10} {:>6} px  max {:>2}  mean {:.3}  (not gated: silhouette anti-aliasing)",
            format!("{scheme_name} body b0"),
            "edge ring",
            edge.n / 3,
            edge.max,
            edge.mean()
        );
        save_case(&dir, scheme_name, &layer, &base, rect)?;

        for offset in OFFSETS {
            let target = b0 + offset;
            let Some(g) = grey_for_body(&overlay_params, target) else {
                println!(
                    "{:<24} body {target:+.3}: no backdrop grey gives this body, n/a",
                    format!("{scheme_name} b0{offset:+.1}")
                );
                continue;
            };
            let case = run_case(gpu, &overlay_params, &layer, rect, g);
            let g8 = (g * 255.0).round() / 255.0;
            let off = luma(body_of(&overlay_params, g8)) - b0;
            print_rows(
                &case,
                &format!("{scheme_name} b0{off:+.2}"),
                off.abs(),
                &mut failed,
            );
        }
    }
    println!("\nPNGs in {}", dir.display());
    Ok(failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHAPE: Shape = Shape {
        half_w: 200.0,
        half_h: 80.0,
        radius: 60.0,
    };

    #[test]
    fn regions_of_the_dock_shape() {
        // Offsets from the centre: left side, top edge, top-left arc, deep inside, outside.
        assert_eq!(classify(&SHAPE, -195.5, 0.0), Region::Sides);
        assert_eq!(classify(&SHAPE, 0.0, -75.5), Region::Hairlines);
        assert_eq!(classify(&SHAPE, -165.5, -55.5), Region::Corners);
        assert_eq!(classify(&SHAPE, 0.0, 0.0), Region::Deep);
        assert_eq!(classify(&SHAPE, 0.0, -85.0), Region::Outside);
        // The silhouette pixel is the edge ring, not a side.
        assert_eq!(classify(&SHAPE, -199.8, 0.0), Region::Edge);
    }

    #[test]
    fn body_of_a_grey_backdrop_matches_the_doc_numbers() {
        let params = GlassParams::default();
        // Light scheme at appearance 0.5: grey 0.35 gives about 0.46, and the inverse finds it.
        let b0 = luma(body_of(&params, 0.35));
        assert!((b0 - params.resolve().overlay_body).abs() < 1e-4);
        let g = grey_for_body(&params, b0).unwrap();
        assert!((g - 0.35).abs() < 1e-3, "{g}");
        // A body darker than the veil's floor does not exist.
        assert!(grey_for_body(&params, 0.01).is_none());
    }
}
