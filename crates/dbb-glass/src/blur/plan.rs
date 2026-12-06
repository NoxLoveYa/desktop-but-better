//! Region-independent shape of a chain and the uniforms and draw sizes of its passes.

use super::{max_sigma_px, supported_decimation, Kernel, MAX_TAPS};
use crate::geom::Rect;

/// What [`BlurChain::set_region`](super::BlurChain::set_region) had to do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RegionUpdate {
    /// The region (and the reserve) were already as asked: nothing was written.
    Unchanged,
    /// Same size, another position: the uniforms were rewritten.
    Moved,
    /// Another size within the reserve: the uniforms and the draw sizes were rewritten, the
    /// textures kept.
    Resized,
    /// The region or the reserve outgrew the textures: the chain was rebuilt, once.
    Reallocated,
}

/// u32 words of the blur uniform (`struct Blur` in blur.wgsl): a 64-byte head, then one vec4
/// per tap, `MAX_TAPS + 1` of them.
const UNIFORM_WORDS: usize = 16 + 4 * (MAX_TAPS + 1);

/// Where one pass reads and writes, in the units of the uniform.
struct PassGeometry {
    /// Source uv of the output's top-left corner, and the source uv the output covers.
    src_origin: [f32; 2],
    src_extent: [f32; 2],
    /// Source uv covered by one source pixel along the blur axis.
    axis_uv_per_px: [f32; 2],
    out_size: [f32; 2],
    /// Downsample pass: the source pixel the output's top-left corner maps to, and the uv of
    /// one source pixel on each axis.
    origin_px: [f32; 2],
    texel_uv: [f32; 2],
}

fn pack_head(geometry: &PassGeometry, tap_count: usize, block: u32) -> [u32; UNIFORM_WORDS] {
    let mut data = [0u32; UNIFORM_WORDS];
    let head = [
        geometry.src_origin[0],
        geometry.src_origin[1],
        geometry.src_extent[0],
        geometry.src_extent[1],
        geometry.axis_uv_per_px[0],
        geometry.axis_uv_per_px[1],
        geometry.out_size[0],
        geometry.out_size[1],
        geometry.origin_px[0],
        geometry.origin_px[1],
        geometry.texel_uv[0],
        geometry.texel_uv[1],
    ];
    for (slot, value) in data.iter_mut().zip(head) {
        *slot = value.to_bits();
    }
    data[12] = tap_count as u32;
    data[13] = block;
    // `coord_max`: the centre of the last output pixel. The shader clamps its fragment
    // position to it, so the border texel a pass draws beyond its size repeats the edge.
    data[14] = (geometry.out_size[0] - 0.5).to_bits();
    data[15] = (geometry.out_size[1] - 0.5).to_bits();
    data
}

/// Linear-sampling pass: `taps[0]` is the centre, then one paired fetch per tap. The kernel
/// and the offsets are in pixels of the pass's source.
fn pack_linear(kernel: &Kernel, geometry: &PassGeometry) -> [u32; UNIFORM_WORDS] {
    let mut data = pack_head(geometry, kernel.taps.len(), 0);
    // taps[0] at u32 index 16, then one vec4 per tap.
    data[16] = 0.0f32.to_bits();
    data[17] = kernel.centre.to_bits();
    for (k, tap) in kernel.taps.iter().enumerate() {
        data[20 + 4 * k] = tap[0].to_bits();
        data[21 + 4 * k] = tap[1].to_bits();
    }
    data
}

/// Downsample pass: the mean of `block x block` source pixels per output pixel.
fn pack_downsample(block: u32, geometry: &PassGeometry) -> [u32; UNIFORM_WORDS] {
    pack_head(geometry, 0, block)
}

/// Everything about a chain that does not depend on its region.
pub(super) struct Shape {
    pub(super) scale: u32,
    kernel: Kernel,
    /// Backdrop rows and columns read beyond the region; a multiple of `scale`.
    pad: u32,
    backdrop: [u32; 2],
}

/// Sizes of the three targets for a region of at most `reserve` (a multiple of the
/// decimation): block averages, horizontal output, vertical output (the chain's output).
pub(super) struct TargetSizes {
    pub(super) downsample: [u32; 2],
    pub(super) horizontal: [u32; 2],
    pub(super) vertical: [u32; 2],
}

impl Shape {
    pub(super) fn new(backdrop: &wgpu::Texture, sigma: f32, decimation: u32) -> Self {
        let scale = supported_decimation(decimation);
        let kernel = Kernel::gaussian(sigma.min(max_sigma_px(scale)) / scale as f32);
        // The radius is in decimated pixels: `pad` is a multiple of `scale` by construction.
        let pad = kernel.radius() * scale;
        Self {
            scale,
            kernel,
            pad,
            backdrop: [backdrop.width(), backdrop.height()],
        }
    }

    /// `size` rounded up to a multiple of the decimation.
    pub(super) fn round(&self, size: [u32; 2]) -> [u32; 2] {
        size.map(|n| n.next_multiple_of(self.scale))
    }

    /// The pass sizes for a region of `size` (rounded): the horizontal pass writes `pad` rows
    /// above and below, the downsample pass `pad` on every side.
    pub(super) fn target_sizes(&self, size: [u32; 2]) -> TargetSizes {
        let (s, pad) = (self.scale, self.pad);
        TargetSizes {
            downsample: [(size[0] + 2 * pad) / s, (size[1] + 2 * pad) / s],
            horizontal: [size[0] / s, (size[1] + 2 * pad) / s],
            vertical: [size[0] / s, size[1] / s],
        }
    }
}

/// Uniform words and draw size of one pass.
pub(super) struct PassPlan {
    pub(super) uniforms: [u32; UNIFORM_WORDS],
    pub(super) viewport: [u32; 2],
}

pub(super) struct ChainPlan {
    pub(super) downsample: Option<PassPlan>,
    pub(super) horizontal: PassPlan,
    pub(super) vertical: PassPlan,
}

/// The uniforms and draw sizes of the chain over `region` (size rounded) with targets of
/// `tex` (the sizes for the reserve). With `tex` equal to the region's own sizes this is
/// exactly what a chain without a reserve uses.
pub(super) fn plan_chain(shape: &Shape, tex: &TargetSizes, region: Rect) -> ChainPlan {
    let (scale, pad) = (shape.scale, shape.pad);
    let (bw, bh) = (shape.backdrop[0] as f32, shape.backdrop[1] as f32);
    let (rw, rh, padf) = (region.w as f32, region.h as f32, pad as f32);
    // The Gaussian passes work in decimated pixels: `h_size` is the horizontal output
    // (region + `pad` rows above and below), `v_size` the chain's output.
    let sizes = shape.target_sizes([region.w, region.h]);
    let (h_size, v_size) = (sizes.horizontal, sizes.vertical);
    // The kernel radius in decimated pixels: how far the Gaussian passes reach.
    let radius = (pad / scale) as f32;
    let linear = |geometry: &PassGeometry, viewport: [u32; 2]| PassPlan {
        uniforms: pack_linear(&shape.kernel, geometry),
        viewport,
    };

    let (downsample, horizontal) = if scale == 1 {
        // Horizontal: backdrop -> (region + pad rows above and below), linear taps.
        let geometry = PassGeometry {
            src_origin: [region.x as f32 / bw, (region.y as f32 - padf) / bh],
            src_extent: [rw / bw, (rh + 2.0 * padf) / bh],
            axis_uv_per_px: [1.0 / bw, 0.0],
            out_size: [h_size[0] as f32, h_size[1] as f32],
            origin_px: [0.0; 2],
            texel_uv: [0.0; 2],
        };
        (None, linear(&geometry, h_size))
    } else {
        // Downsample: backdrop -> block averages of (region + pad on every side), 1/d size.
        // Every source pixel of the region and of its padding lands in exactly one block.
        let a_size = sizes.downsample;
        let geometry = PassGeometry {
            src_origin: [0.0; 2],
            src_extent: [0.0; 2],
            axis_uv_per_px: [0.0; 2],
            out_size: [a_size[0] as f32, a_size[1] as f32],
            origin_px: [region.x as f32 - padf, region.y as f32 - padf],
            texel_uv: [1.0 / bw, 1.0 / bh],
        };
        let downsample = PassPlan {
            uniforms: pack_downsample(scale, &geometry),
            viewport: a_size,
        };
        // Horizontal: block averages -> (region + pad rows above and below) at 1/d size.
        // Output pixel i reads texel `radius + i` and its neighbours at texel centres.
        let (aw, ah) = (tex.downsample[0] as f32, tex.downsample[1] as f32);
        let geometry = PassGeometry {
            src_origin: [radius / aw, 0.0],
            src_extent: [h_size[0] as f32 / aw, a_size[1] as f32 / ah],
            axis_uv_per_px: [1.0 / aw, 0.0],
            out_size: [h_size[0] as f32, a_size[1] as f32],
            origin_px: [0.0; 2],
            texel_uv: [0.0; 2],
        };
        (Some(downsample), linear(&geometry, h_size))
    };

    // Vertical: horizontal target -> region, at the horizontal target's resolution
    // (decimated or not), reading texel centres.
    let (hw, hh) = (tex.horizontal[0] as f32, tex.horizontal[1] as f32);
    let geometry = PassGeometry {
        src_origin: [0.0, radius / hh],
        src_extent: [h_size[0] as f32 / hw, v_size[1] as f32 / hh],
        axis_uv_per_px: [0.0, 1.0 / hh],
        out_size: [v_size[0] as f32, v_size[1] as f32],
        origin_px: [0.0; 2],
        texel_uv: [0.0; 2],
    };
    // One texel past the output (where the reserve leaves room), repeating its last row and
    // column: the glass shader's bilinear fetch near the region's edge reads them, where a
    // chain with no reserve would have clamped to the edge.
    let viewport = [
        (v_size[0] + 1).min(tex.vertical[0]),
        (v_size[1] + 1).min(tex.vertical[1]),
    ];
    ChainPlan {
        downsample,
        horizontal,
        vertical: linear(&geometry, viewport),
    }
}

/// Timestamp writes for pass slot `slot`, writing only the beginning and/or the end index:
/// the downsample pass writes the beginning of the horizontal slot and the horizontal pass
/// its end, so the slot times both.
pub(super) fn span_writes(
    ts: Option<(&wgpu::QuerySet, u32)>,
    slot: u32,
    begin: bool,
    end: bool,
) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
    ts.map(|(query_set, base)| wgpu::RenderPassTimestampWrites {
        query_set,
        beginning_of_pass_write_index: begin.then_some(base + slot * 2),
        end_of_pass_write_index: end.then_some(base + slot * 2 + 1),
    })
}
