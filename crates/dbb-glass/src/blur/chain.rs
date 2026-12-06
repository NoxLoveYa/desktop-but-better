//! `BlurChain`: the downsample, horizontal and vertical passes of one glass, with their textures.

use wgpu::util::DeviceExt;

use super::{
    plan::{plan_chain, span_writes, PassPlan, RegionUpdate, Shape},
    BlurPass, BlurPipeline, SLOT_HORIZONTAL, SLOT_VERTICAL,
};
use crate::{geom::Rect, gpu::Gpu};

/// What the passes of a [`BlurChain`] draw ([`BlurChain::pass_sizes`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlurPassSizes {
    /// The downsample pass of a decimated chain.
    pub downsample: Option<[u32; 2]>,
    /// The horizontal pass.
    pub horizontal: [u32; 2],
    /// The vertical pass.
    pub vertical: [u32; 2],
    /// 1, 2, 4 or 8: the blur runs at 1/decimation of the backdrop's resolution.
    pub decimation: u32,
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
        let tex = shape.target_sizes(reserve);
        let plan = plan_chain(&shape, &tex, region);
        let mut allocations = 0;

        let mut make_pass =
            |label: &str, source: &wgpu::Texture, target_size: [u32; 2], plan: &PassPlan| {
                allocations += 3;
                blur_pass(gpu, shared, label, source, target_size, plan)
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

    /// What the passes draw now, in pixels of their own targets: the horizontal and the vertical
    /// pass, and the downsample pass of a decimated chain. For the traces; nothing is allocated
    /// or changed.
    pub fn pass_sizes(&self) -> BlurPassSizes {
        BlurPassSizes {
            downsample: self.downsample.as_ref().map(|d| d.viewport),
            horizontal: self.horizontal.viewport,
            vertical: self.vertical.viewport,
            decimation: self.shape.scale,
        }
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

/// One pass of a chain: its uniform buffer, target and bind group over `source`.
fn blur_pass(
    gpu: &Gpu,
    shared: &BlurPipeline,
    label: &str,
    source: &wgpu::Texture,
    target_size: [u32; 2],
    plan: &PassPlan,
) -> BlurPass {
    let device = &gpu.device;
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
    BlurPass {
        bind_group,
        target_view: target.create_view(&wgpu::TextureViewDescriptor::default()),
        target,
        uniforms: buffer,
        viewport: plan.viewport,
    }
}
