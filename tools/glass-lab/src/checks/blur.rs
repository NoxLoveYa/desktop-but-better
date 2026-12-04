//! Check D: the blur chain against an exact CPU Gaussian.

use dbb_glass::{GlassParams, Gpu};

use crate::render;
/// One blur self-test row: sigma in full-resolution px, decimation, and the PASS band
/// against the exact CPU Gaussian (mean and max error in 8-bit levels, minimum PSNR in dB).
struct BlurCheck {
    sigma: f32,
    decimation: u32,
    max_mean: f64,
    max_max: f64,
    min_psnr: f64,
}

/// Blur self-test rows. Decimation 1 must match the exact Gaussian to 1.1 levels max (the
/// rounding of the 8-bit target and the bilinear weights).
///
/// Above 1 the chain is an approximation by design: a downsample pass box-averages `d x d`
/// blocks into an 8-bit texture (a variance of `(d^2 - 1) / 12` px the exact Gaussian does
/// not have, and one more rounding) and the glass shader samples the decimated output
/// bilinearly. The error is largest at the bottom of each automatic range (sigma 4 at 2x, 12
/// at 4x, 36 at 8x: the per-pass sigma is only 2, 3 and 4.5 decimated px) and on the
/// synthetic `pattern` backdrop, which is all fine detail. Before every source row and
/// column reached the output (one bilinear tap per decimated pixel dropped 2 of 4 at 4x) the
/// worst case was mean 2.9 / max 27 / 35.3 dB (`pattern`, sigma 12 at 4x) and the band was
/// mean 3.5, max 35, PSNR 33. Measured now, `pattern` / wallpaper, mean / max / PSNR: sigma
/// 4 at 2x 0.81 / 7.4 / 47.7 dB and 0.26 / 7.0 / 57.1 dB, 6 at 2x 0.33 / 2.4 / 56.0 dB,
/// 12 at 4x 0.40 / 2.8 / 54.0 dB, 40 at 4x 0.22 / 2.0 / 59.2 dB, 36 at 8x 0.32 / 4.9 /
/// 55.3 dB, 40 at 8x 0.30 / 4.5 / 56.0 dB, 80 at 8x 0.24 / 2.1 / 58.6 dB (the README has
/// them all). The band is the worst of those plus about 20 %: mean 1.0 level, max 9, PSNR
/// 45 dB.
const BLUR_CHECKS: [BlurCheck; 9] = [
    BlurCheck {
        sigma: 6.0,
        decimation: 1,
        max_mean: 0.5,
        max_max: 1.1,
        min_psnr: 50.0,
    },
    BlurCheck {
        sigma: 3.9,
        decimation: 1,
        max_mean: 0.5,
        max_max: 1.1,
        min_psnr: 50.0,
    },
    BlurCheck {
        sigma: 4.0,
        decimation: 2,
        max_mean: 1.0,
        max_max: 9.0,
        min_psnr: 45.0,
    },
    BlurCheck {
        sigma: 6.0,
        decimation: 2,
        max_mean: 1.0,
        max_max: 9.0,
        min_psnr: 45.0,
    },
    BlurCheck {
        sigma: 12.0,
        decimation: 4,
        max_mean: 1.0,
        max_max: 9.0,
        min_psnr: 45.0,
    },
    BlurCheck {
        sigma: 40.0,
        decimation: 4,
        max_mean: 1.0,
        max_max: 9.0,
        min_psnr: 45.0,
    },
    BlurCheck {
        sigma: 36.0,
        decimation: 8,
        max_mean: 1.0,
        max_max: 9.0,
        min_psnr: 45.0,
    },
    BlurCheck {
        sigma: 40.0,
        decimation: 8,
        max_mean: 1.0,
        max_max: 9.0,
        min_psnr: 45.0,
    },
    BlurCheck {
        sigma: 80.0,
        decimation: 8,
        max_mean: 1.0,
        max_max: 9.0,
        min_psnr: 45.0,
    },
];

/// Runs `BLUR_CHECKS` on one backdrop and prints a PASS / FAIL line per row. Returns the
/// number of failed rows.
pub fn blur_checks(
    gpu: &Gpu,
    texture: &wgpu::Texture,
    rgba: &[u8],
    centre: [i32; 2],
    params: &GlassParams,
) -> usize {
    let mut failed = 0;
    for check in &BLUR_CHECKS {
        let pinned = params.clone().with_blur(check.sigma, check.decimation);
        let e = render::blur_selftest(gpu, texture, rgba, centre, &pinned);
        let ok = e.mean <= check.max_mean && e.max <= check.max_max && e.psnr >= check.min_psnr;
        failed += usize::from(!ok);
        println!(
            "blur vs exact CPU Gaussian, sigma {} decimation {}: mean {:.3}, max {:.2} levels, PSNR {:.1} dB (band: mean <= {}, max <= {}, PSNR >= {}) {}",
            check.sigma,
            check.decimation,
            e.mean,
            e.max,
            e.psnr,
            check.max_mean,
            check.max_max,
            check.min_psnr,
            if ok { "PASS" } else { "FAIL" }
        );
    }
    failed
}
