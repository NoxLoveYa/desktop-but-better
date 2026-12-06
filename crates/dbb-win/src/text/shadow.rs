//! The blurred shadow of a label's coverage, and the white RGBA both images are made of.

use super::{Shadow, ShadowImage, MAX_BLUR};

/// White RGBA with `alpha` as the alpha channel.
pub(super) fn white_with_alpha(alpha: &[u8]) -> Vec<u8> {
    alpha.iter().flat_map(|&a| [255, 255, 255, a]).collect()
}

/// The shadow of the coverage `alpha` (`size` pixels): copied into a bigger image, blurred.
pub(super) fn shadow_image(alpha: &[u8], size: [u32; 2], shadow: Shadow) -> ShadowImage {
    let blur = shadow.blur.min(MAX_BLUR);
    let sigma = blur as f32 / 2.0;
    let reach = (sigma * 3.0).ceil() as usize;
    let [w, h] = size.map(|v| v as usize);
    let (sw, sh) = (w + 2 * reach, h + 2 * reach);
    let mut grown = vec![0.0f32; sw * sh];
    for y in 0..h {
        for x in 0..w {
            grown[(y + reach) * sw + x + reach] = f32::from(alpha[y * w + x]) / 255.0;
        }
    }
    if reach > 0 {
        let kernel = gaussian_kernel(sigma, reach);
        grown = blur_axis(&grown, sw, sh, &kernel, true);
        grown = blur_axis(&grown, sw, sh, &kernel, false);
    }
    let alpha: Vec<u8> = grown
        .iter()
        .map(|v| (v * 255.0 + 0.5).clamp(0.0, 255.0) as u8)
        .collect();
    ShadowImage {
        rgba: white_with_alpha(&alpha),
        size: [sw as u32, sh as u32],
        origin: [
            shadow.offset[0] - reach as i32,
            shadow.offset[1] - reach as i32,
        ],
    }
}

/// A normalised Gaussian of `2 * reach + 1` taps.
fn gaussian_kernel(sigma: f32, reach: usize) -> Vec<f32> {
    let mut kernel: Vec<f32> = (0..=2 * reach)
        .map(|i| {
            let d = i as f32 - reach as f32;
            (-d * d / (2.0 * sigma * sigma)).exp()
        })
        .collect();
    let sum: f32 = kernel.iter().sum();
    kernel.iter_mut().for_each(|k| *k /= sum);
    kernel
}

/// One pass of a separable blur, along x or along y; outside the image counts as zero.
fn blur_axis(src: &[f32], w: usize, h: usize, kernel: &[f32], horizontal: bool) -> Vec<f32> {
    let reach = kernel.len() / 2;
    let mut out = vec![0.0f32; src.len()];
    for y in 0..h {
        for x in 0..w {
            let (pos, len) = if horizontal { (x, w) } else { (y, h) };
            let mut sum = 0.0;
            for (i, k) in kernel.iter().enumerate() {
                let Some(p) = (pos + i).checked_sub(reach).filter(|&p| p < len) else {
                    continue;
                };
                sum += k * if horizontal {
                    src[y * w + p]
                } else {
                    src[p * w + x]
                };
            }
            out[y * w + x] = sum;
        }
    }
    out
}
