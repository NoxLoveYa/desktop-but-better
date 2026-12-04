//! Check B: the default look on dark and light backdrops against bands.

use super::{glass_rect, inner_half, luma_rgb, mean_rgb, saturation, verdict};
use crate::{backdrop::Backdrop, render::composite};
use dbb_glass::{GlassParams, Gpu};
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
