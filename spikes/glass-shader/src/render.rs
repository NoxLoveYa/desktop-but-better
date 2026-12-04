//! One-shot renders to CPU memory, and the checks that go with them.

use crate::{
    blur::{discrete_weights, max_sigma_px, pad_px},
    glass::{GlassRenderer, OutputMode},
    gpu::{copy_full, Gpu, Rect},
    params::{GlassParams, RefParams},
    reference::ReferenceRenderer,
};

fn view(tex: &wgpu::Texture) -> wgpu::TextureView {
    tex.create_view(&wgpu::TextureViewDescriptor::default())
}

fn encoder(gpu: &Gpu) -> wgpu::CommandEncoder {
    gpu.device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default())
}

/// Reference look: returns the full composited image and the canvas rect.
pub fn reference(
    gpu: &Gpu,
    backdrop: &wgpu::Texture,
    centre: [i32; 2],
    params: &RefParams,
) -> (Vec<u8>, Rect) {
    let renderer = ReferenceRenderer::new(gpu, backdrop, centre, params);
    let out = gpu.target("reference output", backdrop.width(), backdrop.height());
    let mut enc = encoder(gpu);
    copy_full(&mut enc, backdrop, &out);
    renderer.encode(&mut enc, None);
    renderer.copy_onto(&mut enc, &out);
    gpu.queue.submit([enc.finish()]);
    (gpu.read_rgba8(&out), renderer.rect)
}

/// Reworked look blended onto the backdrop: full image and the draw rect.
pub fn composite(
    gpu: &Gpu,
    backdrop: &wgpu::Texture,
    centre: [i32; 2],
    params: &GlassParams,
    blur_region: Option<Rect>,
) -> (Vec<u8>, Rect) {
    let renderer = GlassRenderer::new(
        gpu,
        backdrop,
        centre,
        params,
        OutputMode::Composite,
        blur_region,
    );
    let out = gpu.target("composite output", backdrop.width(), backdrop.height());
    let mut enc = encoder(gpu);
    copy_full(&mut enc, backdrop, &out);
    renderer.encode(&mut enc, &view(&out), None);
    gpu.queue.submit([enc.finish()]);
    (gpu.read_rgba8(&out), renderer.rect)
}

/// Reworked look as a premultiplied-alpha layer: rect-sized image and the rect.
pub fn layer(
    gpu: &Gpu,
    backdrop: &wgpu::Texture,
    centre: [i32; 2],
    params: &GlassParams,
) -> (Vec<u8>, Rect) {
    let renderer = GlassRenderer::new(gpu, backdrop, centre, params, OutputMode::Layer, None);
    let out = gpu.target("layer output", renderer.rect.w, renderer.rect.h);
    let mut enc = encoder(gpu);
    renderer.encode(&mut enc, &view(&out), None);
    gpu.queue.submit([enc.finish()]);
    (gpu.read_rgba8(&out), renderer.rect)
}

pub struct DiffStats {
    pub mean_abs: f64,
    pub max_abs: u8,
    pub psnr: f64,
}

/// RGB difference of two images of the same size, restricted to `rect`.
pub fn diff_in_rect(a: &[u8], b: &[u8], width: u32, rect: Rect) -> DiffStats {
    let (mut sum, mut sq, mut max, mut n) = (0f64, 0f64, 0u8, 0f64);
    for y in rect.y..rect.y + rect.h as i32 {
        for x in rect.x..rect.x + rect.w as i32 {
            let i = ((y as u32 * width + x as u32) * 4) as usize;
            for c in 0..3 {
                let d = a[i + c].abs_diff(b[i + c]);
                sum += f64::from(d);
                sq += f64::from(d) * f64::from(d);
                max = max.max(d);
                n += 1.0;
            }
        }
    }
    let mse = sq / n;
    DiffStats {
        mean_abs: sum / n,
        max_abs: max,
        psnr: if mse == 0.0 {
            f64::INFINITY
        } else {
            10.0 * (255.0f64 * 255.0 / mse).log10()
        },
    }
}

/// Premultiplied layer over the backdrop on the CPU, for comparison with the GPU blend.
pub fn over_on_cpu(layer: &[u8], backdrop: &[u8], width: u32, rect: Rect) -> Vec<u8> {
    let mut out = backdrop.to_vec();
    for y in 0..rect.h {
        for x in 0..rect.w {
            let l = ((y * rect.w + x) * 4) as usize;
            let o = (((rect.y as u32 + y) * width + rect.x as u32 + x) * 4) as usize;
            let a = u32::from(layer[l + 3]);
            for c in 0..3 {
                let v = u32::from(layer[l + c]) * 255 + u32::from(out[o + c]) * (255 - a);
                out[o + c] = ((v + 127) / 255).min(255) as u8;
            }
        }
    }
    out
}

pub struct LayerStats {
    pub transparent: usize,
    pub partial: usize,
    pub opaque: usize,
    /// Pixels where rgb > alpha, which a premultiplied layer must not have.
    pub invalid_premultiplied: usize,
    /// Fully transparent pixels whose rgb is not zero.
    pub dirty_transparent: usize,
}

pub fn layer_stats(layer: &[u8]) -> LayerStats {
    let mut s = LayerStats {
        transparent: 0,
        partial: 0,
        opaque: 0,
        invalid_premultiplied: 0,
        dirty_transparent: 0,
    };
    for px in layer.as_chunks::<4>().0 {
        match px[3] {
            0 => {
                s.transparent += 1;
                if px[..3].iter().any(|&c| c != 0) {
                    s.dirty_transparent += 1;
                }
            }
            255 => s.opaque += 1,
            _ => s.partial += 1,
        }
        if px[..3].iter().any(|&c| c > px[3]) {
            s.invalid_premultiplied += 1;
        }
    }
    s
}

/// Exact separable Gaussian on the CPU (clamp-to-edge) of `sigma` full-resolution px,
/// truncated where the GPU chain's kernel ends (`pad_px`: its radius times the decimation).
fn cpu_blur(
    backdrop: &[u8],
    bw: u32,
    bh: u32,
    region: Rect,
    sigma: f32,
    decimation: u32,
) -> Vec<f32> {
    let sigma = sigma.clamp(0.1, max_sigma_px(decimation));
    let radius = pad_px(sigma, decimation) as i32;
    let w = discrete_weights(sigma, radius as usize);
    let (rw, rh) = (region.w as usize, region.h as usize);
    let at = |x: i32, y: i32, c: usize| -> f32 {
        let xx = x.clamp(0, bw as i32 - 1) as usize;
        let yy = y.clamp(0, bh as i32 - 1) as usize;
        f32::from(backdrop[(yy * bw as usize + xx) * 4 + c])
    };
    let rows = rh + 2 * radius as usize;
    let mut horizontal = vec![0f32; rows * rw * 3];
    for r in 0..rows {
        let y = region.y - radius + r as i32;
        for x in 0..rw {
            for c in 0..3 {
                let mut s = 0.0;
                for i in -radius..=radius {
                    s += w[i.unsigned_abs() as usize] * at(region.x + x as i32 + i, y, c);
                }
                horizontal[(r * rw + x) * 3 + c] = s;
            }
        }
    }
    let mut out = vec![0f32; rw * rh * 3];
    for y in 0..rh {
        for x in 0..rw {
            for c in 0..3 {
                let mut s = 0.0;
                for i in -radius..=radius {
                    let r = (y as i32 + radius + i) as usize;
                    s += w[i.unsigned_abs() as usize] * horizontal[(r * rw + x) * 3 + c];
                }
                out[(y * rw + x) * 3 + c] = s;
            }
        }
    }
    out
}

/// Error of the GPU blur against the exact CPU Gaussian, in 8-bit levels.
#[derive(Clone, Copy, Debug)]
pub struct BlurError {
    pub mean: f64,
    pub max: f64,
    pub psnr: f64,
}

/// Bilinear read of an RGBA8 image at the centre of full-resolution pixel (`x`, `y`) of a
/// region whose image was rendered at 1 / `decimation` of its size, clamp-to-edge. This is
/// how the glass shader reads the decimated blur output.
fn upsampled(image: &[u8], size: [u32; 2], decimation: u32, x: u32, y: u32, c: usize) -> f32 {
    let d = decimation as f32;
    let coord = |p: u32, n: u32| {
        let f = ((p as f32 + 0.5) / d - 0.5).clamp(0.0, (n - 1) as f32);
        let i0 = f.floor() as u32;
        (i0, (i0 + 1).min(n - 1), f - i0 as f32)
    };
    let (x0, x1, fx) = coord(x, size[0]);
    let (y0, y1, fy) = coord(y, size[1]);
    let at = |xx: u32, yy: u32| f32::from(image[((yy * size[0] + xx) * 4) as usize + c]);
    let top = at(x0, y0) + (at(x1, y0) - at(x0, y0)) * fx;
    let bottom = at(x0, y1) + (at(x1, y1) - at(x0, y1)) * fx;
    top + (bottom - top) * fy
}

/// GPU linear-tap blur vs exact CPU Gaussian over the blurred region, in 8-bit levels. At
/// decimation above 1 the decimated GPU output is read back the way the glass shader samples
/// it (bilinear, per full-resolution pixel).
pub fn blur_selftest(
    gpu: &Gpu,
    backdrop_tex: &wgpu::Texture,
    backdrop_rgba: &[u8],
    centre: [i32; 2],
    params: &GlassParams,
) -> BlurError {
    let renderer = GlassRenderer::new(
        gpu,
        backdrop_tex,
        centre,
        params,
        OutputMode::Composite,
        None,
    );
    let chain = renderer.blur.as_ref().expect("resolved blur sigma > 0");
    let out = gpu.target("selftest", backdrop_tex.width(), backdrop_tex.height());
    let mut enc = encoder(gpu);
    renderer.encode(&mut enc, &view(&out), None);
    gpu.queue.submit([enc.finish()]);
    let gpu_pixels = gpu.read_rgba8(chain.output());
    let size = [chain.output().width(), chain.output().height()];

    let resolved = params.resolve();
    let decimation = resolved.decimation;
    let region = chain.region;
    let expected = cpu_blur(
        backdrop_rgba,
        backdrop_tex.width(),
        backdrop_tex.height(),
        region,
        resolved.chain_sigma_px(),
        decimation,
    );
    let (mut sum, mut sq, mut max, mut n) = (0f64, 0f64, 0f64, 0f64);
    for y in 0..region.h {
        for x in 0..region.w {
            let e = &expected[((y * region.w + x) * 3) as usize..][..3];
            for (c, &want) in e.iter().enumerate() {
                let got = upsampled(&gpu_pixels, size, decimation, x, y, c);
                let d = f64::from((got - want).abs());
                sum += d;
                sq += d * d;
                max = max.max(d);
                n += 1.0;
            }
        }
    }
    let mse = sq / n;
    BlurError {
        mean: sum / n,
        max,
        psnr: if mse == 0.0 {
            f64::INFINITY
        } else {
            10.0 * (255.0f64 * 255.0 / mse).log10()
        },
    }
}
