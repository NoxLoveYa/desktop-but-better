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

use wgpu::util::DeviceExt;

use crate::{
    geom::Rect,
    gpu::{clamp_linear_sampler, fullscreen_pipeline, pass_bind_group_layout, Gpu},
};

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
    uniforms: wgpu::Buffer,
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
}

impl BlurPipeline {
    /// Compiles `blur.wgsl` and builds the pipeline. Do this once per device.
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("blur"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/blur.wgsl").into()),
        });
        let layout = pass_bind_group_layout(device, "blur layout");
        let pipeline = fullscreen_pipeline(device, "blur", &module, &layout, None);
        Self {
            layout,
            pipeline,
            sampler: clamp_linear_sampler(device),
        }
    }
}

/// The blur of one glass: an optional downsample pass, then horizontal and vertical passes over
/// a region of the backdrop, with their textures and bind groups built once.
///
/// The chain is built for one sigma and decimation; a change to either means a new chain (see
/// [`GlassRenderer::needs_rebuild`](crate::GlassRenderer::needs_rebuild)). The region can move
/// and change size without one: [`set_region`](Self::set_region) rewrites the uniforms of the
/// passes (and their viewports) and allocates nothing as long as the new region fits the
/// *reserve*, the largest region size the textures were allocated for
/// ([`with_reserve`](Self::with_reserve); a chain without one reserves its first region).
/// A region beyond the reserve reallocates once and grows the reserve, which never shrinks.
///
/// [`output`](Self::output) is the blurred region at the top-left of the output texture, which
/// is the size of the reserve; [`output_region`](Self::output_region) is the canvas region the
/// whole texture spans, the value the glass shader needs as its `blur_region`.
pub struct BlurChain {
    shared: BlurPipeline,
    backdrop: wgpu::Texture,
    sigma: f32,
    shape: Shape,
    /// Decimated chains only: backdrop -> block averages of the region plus `pad` on every
    /// side, at 1/d size.
    downsample: Option<BlurPass>,
    horizontal: BlurPass,
    vertical: BlurPass,
    /// Backdrop region the output covers (size rounded up to a multiple of the decimation).
    pub region: Rect,
    /// Largest region size the textures were allocated for (a multiple of the decimation).
    reserve: [u32; 2],
    /// Buffers, textures and bind groups created over the chain's life.
    allocations: u32,
}

/// What [`BlurChain::set_region`] had to do.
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
struct Shape {
    scale: u32,
    kernel: Kernel,
    /// Backdrop rows and columns read beyond the region; a multiple of `scale`.
    pad: u32,
    backdrop: [u32; 2],
}

/// Sizes of the three targets for a region of at most `reserve` (a multiple of the
/// decimation): block averages, horizontal output, vertical output (the chain's output).
struct TargetSizes {
    downsample: [u32; 2],
    horizontal: [u32; 2],
    vertical: [u32; 2],
}

impl Shape {
    fn new(backdrop: &wgpu::Texture, sigma: f32, decimation: u32) -> Self {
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
    fn round(&self, size: [u32; 2]) -> [u32; 2] {
        size.map(|n| n.next_multiple_of(self.scale))
    }

    /// The pass sizes for a region of `size` (rounded): the horizontal pass writes `pad` rows
    /// above and below, the downsample pass `pad` on every side.
    fn target_sizes(&self, size: [u32; 2]) -> TargetSizes {
        let (s, pad) = (self.scale, self.pad);
        TargetSizes {
            downsample: [(size[0] + 2 * pad) / s, (size[1] + 2 * pad) / s],
            horizontal: [size[0] / s, (size[1] + 2 * pad) / s],
            vertical: [size[0] / s, size[1] / s],
        }
    }
}

/// Uniform words and draw size of one pass.
struct PassPlan {
    uniforms: [u32; UNIFORM_WORDS],
    viewport: [u32; 2],
}

struct ChainPlan {
    downsample: Option<PassPlan>,
    horizontal: PassPlan,
    vertical: PassPlan,
}

/// The uniforms and draw sizes of the chain over `region` (size rounded) with targets of
/// `tex` (the sizes for the reserve). With `tex` equal to the region's own sizes this is
/// exactly what a chain without a reserve uses.
fn plan_chain(shape: &Shape, tex: &TargetSizes, region: Rect) -> ChainPlan {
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
fn span_writes(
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

impl BlurChain {
    /// `sigma` in full-resolution px (up to `max_sigma_px(decimation)`), `decimation` 1, 2, 4
    /// or 8 (see `supported_decimation`).
    pub fn new(
        gpu: &Gpu,
        backdrop: &wgpu::Texture,
        region: Rect,
        sigma: f32,
        decimation: u32,
    ) -> Self {
        let shared = BlurPipeline::new(&gpu.device);
        Self::with_pipeline(gpu, &shared, backdrop, region, sigma, decimation)
    }

    /// Same as [`new`](Self::new), reusing a pipeline built once per device. Only the cheap
    /// per-size parts (textures, bind groups, the kernel uniform) are created here.
    pub fn with_pipeline(
        gpu: &Gpu,
        shared: &BlurPipeline,
        backdrop: &wgpu::Texture,
        region: Rect,
        sigma: f32,
        decimation: u32,
    ) -> Self {
        Self::with_reserve(gpu, shared, backdrop, region, [0, 0], sigma, decimation)
    }

    /// Same as [`with_pipeline`](Self::with_pipeline), with textures for regions up to
    /// `reserve` (width, height; at least the region's own size, rounded up to a multiple of
    /// the decimation). [`set_region`](Self::set_region) then moves and resizes the region
    /// without allocating while it fits.
    pub fn with_reserve(
        gpu: &Gpu,
        shared: &BlurPipeline,
        backdrop: &wgpu::Texture,
        region: Rect,
        reserve: [u32; 2],
        sigma: f32,
        decimation: u32,
    ) -> Self {
        let shape = Shape::new(backdrop, sigma, decimation);
        let [w, h] = shape.round([region.w, region.h]);
        let region = Rect { w, h, ..region };
        let reserve = shape.round([reserve[0].max(w), reserve[1].max(h)]);
        Self::build(gpu, shared, backdrop, sigma, shape, region, reserve)
    }

    fn build(
        gpu: &Gpu,
        shared: &BlurPipeline,
        backdrop: &wgpu::Texture,
        sigma: f32,
        shape: Shape,
        region: Rect,
        reserve: [u32; 2],
    ) -> Self {
        let device = &gpu.device;
        let tex = shape.target_sizes(reserve);
        let plan = plan_chain(&shape, &tex, region);
        let mut allocations = 0;

        let mut make_pass =
            |label: &str, source: &wgpu::Texture, target_size: [u32; 2], plan: &PassPlan| {
                let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents: bytemuck::cast_slice(&plan.uniforms),
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                });
                let target = gpu.target(label, target_size[0], target_size[1]);
                let source_view = source.create_view(&wgpu::TextureViewDescriptor::default());
                let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(label),
                    layout: &shared.layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&shared.sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&source_view),
                        },
                    ],
                });
                allocations += 3;
                BlurPass {
                    bind_group,
                    target_view: target.create_view(&wgpu::TextureViewDescriptor::default()),
                    target,
                    uniforms: buffer,
                    viewport: plan.viewport,
                }
            };

        let downsample = plan
            .downsample
            .as_ref()
            .map(|p| make_pass("blur downsample", backdrop, tex.downsample, p));
        let horizontal = make_pass(
            "blur horizontal",
            downsample.as_ref().map_or(backdrop, |d| &d.target),
            tex.horizontal,
            &plan.horizontal,
        );
        let vertical = make_pass(
            "blur vertical",
            &horizontal.target,
            tex.vertical,
            &plan.vertical,
        );

        Self {
            shared: shared.clone(),
            backdrop: backdrop.clone(),
            sigma,
            shape,
            downsample,
            horizontal,
            vertical,
            region,
            reserve,
            allocations,
        }
    }

    /// The blurred region at the top-left of the output texture (`self.region` in size,
    /// divided by the decimation when decimated). The texture is as large as the reserve; see
    /// [`output_region`](Self::output_region).
    pub fn output(&self) -> &wgpu::Texture {
        &self.vertical.target
    }

    /// The canvas region the whole output texture spans: `self.region` for a chain with no
    /// spare reserve, larger than it otherwise. What a shader that samples
    /// [`output`](Self::output) by canvas position must divide by.
    pub fn output_region(&self) -> Rect {
        let out = &self.vertical.target;
        Rect {
            w: out.width() * self.shape.scale,
            h: out.height() * self.shape.scale,
            ..self.region
        }
    }

    /// The largest region size the textures hold (width, height in full-resolution px).
    pub fn reserve(&self) -> [u32; 2] {
        self.reserve
    }

    /// Textures the chain owns: the two Gaussian targets, and the downsample target of a
    /// decimated chain.
    pub fn texture_count(&self) -> u32 {
        2 + u32::from(self.downsample.is_some())
    }

    /// Buffers, textures and bind groups the chain created since it was built, including
    /// those of every reallocation. A [`set_region`](Self::set_region) that fits does not
    /// change it: tests read it before and after.
    pub fn allocations(&self) -> u32 {
        self.allocations
    }

    /// True when [`set_region_reserving`](Self::set_region_reserving) with these arguments
    /// allocates nothing.
    pub fn fits(&self, region: Rect, reserve: [u32; 2]) -> bool {
        let need = self
            .shape
            .round([region.w.max(reserve[0]), region.h.max(reserve[1])]);
        need[0] <= self.reserve[0] && need[1] <= self.reserve[1]
    }

    /// Moves and resizes the blurred region. Within the reserve this rewrites the three
    /// uniforms (`queue.write_buffer`) and the draw sizes, and nothing is allocated; the
    /// output equals that of a chain built for `region`, in the top-left `region` size (in
    /// decimated pixels) of [`output`](Self::output). A region beyond the reserve rebuilds
    /// the chain once with a reserve that holds it.
    ///
    /// Call it before encoding the frame that uses the new region, and submit after: like
    /// every `write_buffer`, the new uniforms are seen by the commands submitted after the
    /// call, not by earlier ones.
    pub fn set_region(&mut self, gpu: &Gpu, region: Rect) -> RegionUpdate {
        self.set_region_reserving(gpu, region, [0, 0])
    }

    /// [`set_region`](Self::set_region) that also grows the reserve to at least `reserve`
    /// (the way to size the textures for the largest region ahead, e.g. a magnified dock).
    pub fn set_region_reserving(
        &mut self,
        gpu: &Gpu,
        region: Rect,
        reserve: [u32; 2],
    ) -> RegionUpdate {
        let [w, h] = self.shape.round([region.w, region.h]);
        let region = Rect { w, h, ..region };
        if !self.fits(region, reserve) {
            let wanted = self.shape.round([
                reserve[0].max(w).max(self.reserve[0]),
                reserve[1].max(h).max(self.reserve[1]),
            ]);
            let shape = Shape::new(&self.backdrop, self.sigma, self.shape.scale);
            let fresh = Self::build(
                gpu,
                &self.shared,
                &self.backdrop,
                self.sigma,
                shape,
                region,
                wanted,
            );
            let allocations = self.allocations + fresh.allocations;
            *self = Self {
                allocations,
                ..fresh
            };
            return RegionUpdate::Reallocated;
        }
        if region == self.region {
            return RegionUpdate::Unchanged;
        }
        let update = if (region.w, region.h) == (self.region.w, self.region.h) {
            RegionUpdate::Moved
        } else {
            RegionUpdate::Resized
        };
        let tex = self.shape.target_sizes(self.reserve);
        let plan = plan_chain(&self.shape, &tex, region);
        let passes = [
            (self.downsample.as_mut(), plan.downsample),
            (Some(&mut self.horizontal), Some(plan.horizontal)),
            (Some(&mut self.vertical), Some(plan.vertical)),
        ];
        for (pass, plan) in passes {
            if let (Some(pass), Some(plan)) = (pass, plan) {
                gpu.queue
                    .write_buffer(&pass.uniforms, 0, bytemuck::cast_slice(&plan.uniforms));
                pass.viewport = plan.viewport;
            }
        }
        self.region = region;
        update
    }

    /// Records the passes: (downsample,) horizontal, vertical. `ts` is a query set and the
    /// first slot: slot `SLOT_HORIZONTAL` times the horizontal pass and the downsample pass
    /// before it, `SLOT_VERTICAL` the vertical pass.
    pub fn encode(&self, encoder: &mut wgpu::CommandEncoder, ts: Option<(&wgpu::QuerySet, u32)>) {
        let passes = [
            (
                self.downsample.as_ref(),
                span_writes(ts, SLOT_HORIZONTAL, true, false),
            ),
            (
                Some(&self.horizontal),
                span_writes(ts, SLOT_HORIZONTAL, self.downsample.is_none(), true),
            ),
            (
                Some(&self.vertical),
                span_writes(ts, SLOT_VERTICAL, true, true),
            ),
        ];
        for (pass, timestamp_writes) in passes {
            let Some(pass) = pass else {
                continue;
            };
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("blur"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &pass.target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            // The pass covers its own size, not the whole target (they differ when the chain
            // reserves more than its region needs).
            let [w, h] = pass.viewport;
            rpass.set_viewport(0.0, 0.0, w as f32, h as f32, 0.0, 1.0);
            rpass.set_scissor_rect(0, 0, w, h);
            rpass.set_pipeline(&self.shared.pipeline);
            rpass.set_bind_group(0, &pass.bind_group, &[]);
            rpass.draw(0..3, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimation_is_one_two_four_or_eight() {
        let got: Vec<u32> = (0..=9).map(supported_decimation).collect();
        assert_eq!(got, vec![1, 1, 2, 2, 4, 4, 4, 4, 8, 8]);
        assert_eq!(supported_decimation(100), 8);
        assert_eq!(max_sigma_px(1), 10.0);
        assert_eq!(max_sigma_px(4), 40.0);
        assert_eq!(max_sigma_px(8), 80.0);
    }

    #[test]
    fn pad_is_the_decimated_kernel_radius_times_the_decimation() {
        // Kernel radius is 2 * pairs, pairs = ceil(3 sigma / 2), sigma in decimated px.
        assert_eq!(pad_px(6.0, 1), 18);
        assert_eq!(pad_px(6.0, 2), 20); // sigma 3: radius 10
        assert_eq!(pad_px(40.0, 4), 120); // sigma 10: radius 30
        assert_eq!(pad_px(12.0, 4), 40); // sigma 3: radius 10
        assert_eq!(pad_px(40.0, 8), 128); // sigma 5: radius 16
        assert_eq!(pad_px(80.0, 8), 240); // sigma 10: radius 30
    }

    #[test]
    fn sigma_above_the_cap_is_clamped() {
        // 40 px at full resolution cannot be built: it is the 10 px kernel.
        assert_eq!(pad_px(40.0, 1), pad_px(10.0, 1));
        assert_eq!(pad_px(40.0, 2), pad_px(20.0, 2));
        assert_eq!(pad_px(100.0, 4), 120);
        assert_eq!(pad_px(200.0, 8), 240);
    }

    #[test]
    fn paired_taps_keep_the_total_weight() {
        for sigma in [0.5f32, 1.5, 3.0, 5.0, 10.0] {
            let kernel = Kernel::gaussian(sigma);
            assert_eq!(kernel.taps.len() as u32 * 2, kernel.radius());
            assert!(kernel.taps.len() <= MAX_TAPS);
            let total = kernel.centre + 2.0 * kernel.taps.iter().map(|t| t[1]).sum::<f32>();
            assert!((total - 1.0).abs() < 1e-5, "sigma {sigma}: {total}");
        }
    }

    #[test]
    fn source_reads_are_the_rounded_region_grown_by_the_pad() {
        let region = Rect {
            x: 100,
            y: 50,
            w: 157,
            h: 161,
        };
        // Sigma 8 at decimation 4: 2 decimated px, radius 6, pad 24; 157 -> 160, 161 -> 164.
        assert_eq!(
            source_reads(region, 8.0, 4),
            Rect {
                x: 76,
                y: 26,
                w: 160 + 48,
                h: 164 + 48
            }
        );
        // At decimation 1 nothing is rounded.
        let reads = source_reads(region, 2.0, 1);
        assert_eq!((reads.w, reads.h), (157 + 12, 161 + 12));
    }

    #[test]
    fn pad_is_a_multiple_of_the_decimation_and_covers_three_sigma() {
        for d in [1u32, 2, 4, 8] {
            let mut sigma = 0.5;
            while sigma <= max_sigma_px(d) {
                let pad = pad_px(sigma, d);
                assert_eq!(pad % d, 0, "sigma {sigma}, decimation {d}");
                assert!(pad as f32 >= (3.0 * sigma).min(2.0 * MAX_TAPS as f32 * d as f32) - 1.0);
                sigma += 0.5;
            }
        }
    }
}
