//! Separable Gaussian pre-blur with the linear-sampling trick.
//!
//! Only the draw rect of the glass is blurred (not the whole backdrop). The horizontal
//! pass writes the rect plus `pad` rows above and below, so the vertical pass has its
//! taps. Optional decimation (1, 2, 4 or 8): the Gaussian passes then render at 1/2, 1/4 or
//! 1/8 size and the kernel is built for `sigma / decimation` in decimated pixels.
//!
//! At decimation 1 there are two passes (horizontal, vertical), both with the
//! linear-sampling trick (one bilinear fetch per pair of taps). Above 1 the horizontal pass
//! cannot read the full-resolution backdrop with a bilinear tap per decimated pixel (or per
//! pair of them): a bilinear fetch covers 2 pixels only, so it would skip 2 of every 4 rows
//! and columns at decimation 4, and more at 8. A downsample pass comes first instead: every
//! `d x d` block of the backdrop is averaged with `(d / 2)^2` fetches placed on pixel
//! corners (each exactly the mean of its 2x2 pixels), into a texture of the region plus
//! `pad` on every side at 1/d size. Every source pixel then reaches the output with the same
//! weight, and the two Gaussian passes read decimated texels at their centres, so the
//! linear-sampling trick is exact there. (Folding the blocks into the Gaussian taps of one
//! first pass gives the same picture, but every output pixel then re-averages the blocks its
//! neighbours already averaged: about 90 us instead of 5 at sigma 40.)
//!
//! The downsample pass shares the timestamp slot of the horizontal pass (`SLOT_HORIZONTAL`
//! spans both), so a frame has the same timed passes at every decimation.
//!
//! `sigma` stays in full-resolution pixels in the API; what one chain can blur is
//! `MAX_SIGMA * decimation`.

use crate::{
    arena::{UniformArena, UniformSlot},
    geom::Rect,
    gpu::{clamp_linear_sampler, fullscreen_pipeline, pass_bind_group_layout},
};

mod chain;
mod plan;

pub use chain::{BlurChain, BlurPassSizes};
pub use plan::RegionUpdate;

/// Taps per side after pairing (radius 32 px, sigma up to ~10.6).
pub const MAX_TAPS: usize = 16;
/// Largest sigma of one pass, in pixels of the (decimated) pass.
pub const MAX_SIGMA: f32 = 10.0;
/// Largest decimation factor of a chain.
pub const MAX_DECIMATION: u32 = 8;

/// Supported decimation factor for a requested one: 1, 2, 4 or 8 pass through, 0 means 1,
/// 3 rounds down to 2, 5 to 7 to 4, anything above 8 is 8.
pub fn supported_decimation(requested: u32) -> u32 {
    match requested {
        0 | 1 => 1,
        2 | 3 => 2,
        4..=7 => 4,
        _ => MAX_DECIMATION,
    }
}

/// Largest sigma, in full-resolution px, a chain of this decimation can blur.
pub fn max_sigma_px(decimation: u32) -> f32 {
    MAX_SIGMA * supported_decimation(decimation) as f32
}

/// Rows and columns of the backdrop the chain's passes read beyond the region it outputs: the
/// kernel radius (in decimated pixels) times the decimation. The vertical pass needs `pad`
/// extra rows from the horizontal pass, and the horizontal pass reads `pad` px sideways
/// (`source_reads`). `sigma_px` is in full-resolution px and is clamped like `BlurChain`
/// does.
pub fn pad_px(sigma_px: f32, decimation: u32) -> u32 {
    let d = supported_decimation(decimation);
    Kernel::gaussian(sigma_px.min(max_sigma_px(d)) / d as f32).radius() * d
}

/// The backdrop pixels a chain over `region` reads: the region rounded up to a multiple of
/// the decimation (as `BlurChain` does), grown by `pad_px` on every side. Every fetch of the
/// first pass lies inside it; `tests/blur.rs` checks that against the GPU.
pub fn source_reads(region: Rect, sigma_px: f32, decimation: u32) -> Rect {
    let d = supported_decimation(decimation);
    let pad = pad_px(sigma_px, d);
    Rect {
        x: region.x - pad as i32,
        y: region.y - pad as i32,
        w: region.w.next_multiple_of(d) + 2 * pad,
        h: region.h.next_multiple_of(d) + 2 * pad,
    }
}

/// Pass slot of the horizontal pass (and of the downsample pass before it) inside one frame's
/// timestamp range.
pub const SLOT_HORIZONTAL: u32 = 0;
/// Pass slot of the vertical pass inside one frame's timestamp range.
pub const SLOT_VERTICAL: u32 = 1;

/// One-sided Gaussian kernel in the shape the blur shader reads: a centre weight and one
/// bilinear fetch per pair of neighbouring taps (the linear-sampling trick).
///
/// The same kernel is used on both sides of the centre, so the total weight is
/// `centre + 2 * sum(taps[..][1])`, which is 1 up to rounding.
pub struct Kernel {
    /// Weight of the centre texel.
    pub centre: f32,
    /// (offset in px, combined weight) per side.
    pub taps: Vec<[f32; 2]>,
}

impl Kernel {
    /// Discrete Gaussian of radius `2 * taps` (3 sigma rounded up to an even radius),
    /// neighbouring weights merged into one bilinear fetch each.
    pub fn gaussian(sigma: f32) -> Self {
        let sigma = sigma.clamp(0.1, MAX_SIGMA);
        let pairs = (((3.0 * sigma).ceil() as usize).div_ceil(2)).clamp(1, MAX_TAPS);
        let weights = discrete_weights(sigma, pairs * 2);
        let mut taps = Vec::with_capacity(pairs);
        for k in 0..pairs {
            let (i, j) = (2 * k + 1, 2 * k + 2);
            let (wi, wj) = (weights[i], weights[j]);
            let weight = wi + wj;
            taps.push([(i as f32 * wi + j as f32 * wj) / weight, weight]);
        }
        Self {
            centre: weights[0],
            taps,
        }
    }

    /// How many pixels the kernel reaches on each side of the centre: two per paired tap.
    pub fn radius(&self) -> u32 {
        2 * self.taps.len() as u32
    }
}

/// Normalised one-sided weights `w[0..=radius]` (`w[0]` is the centre, the rest count twice).
pub fn discrete_weights(sigma: f32, radius: usize) -> Vec<f32> {
    let raw: Vec<f32> = (0..=radius)
        .map(|i| (-((i * i) as f32) / (2.0 * sigma * sigma)).exp())
        .collect();
    let total = raw[0] + 2.0 * raw[1..].iter().sum::<f32>();
    raw.iter().map(|w| w / total).collect()
}

struct BlurPass {
    bind_group: wgpu::BindGroup,
    target: wgpu::Texture,
    target_view: wgpu::TextureView,
    /// Rewritten by `BlurChain::set_region`.
    uniforms: UniformSlot,
    /// Viewport and scissor of the draw, in target pixels: the pass size, which is smaller
    /// than the target when the chain reserves more than its region needs.
    viewport: [u32; 2],
}

/// Shader module, layout, sampler and pipeline of the blur. Built once per device and
/// shared by every chain, so a live tool that rebuilds chains while a slider moves does
/// not recompile the shader.
#[derive(Clone)]
pub struct BlurPipeline {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    /// Where the passes' uniforms live.
    arena: UniformArena,
}

impl BlurPipeline {
    /// Compiles `blur.wgsl` and builds the pipeline. Do this once per device.
    pub fn new(device: &wgpu::Device) -> Self {
        Self::with_arena(device, &UniformArena::new(device))
    }

    /// [`new`](Self::new) with the passes' uniforms in `arena`, which a scene shares between its pipelines.
    pub(crate) fn with_arena(device: &wgpu::Device, arena: &UniformArena) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("blur"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/blur.wgsl").into()),
        });
        let layout = pass_bind_group_layout(device, "blur layout");
        let pipeline = fullscreen_pipeline(device, "blur", &module, &layout, None);
        Self {
            layout,
            pipeline,
            sampler: clamp_linear_sampler(device),
            arena: arena.clone(),
        }
    }
}

#[cfg(test)]
mod tests;
