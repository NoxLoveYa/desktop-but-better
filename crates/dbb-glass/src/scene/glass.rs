//! Glass item state: the blur chain or snapshot, the destination bindings and their uniforms.

use crate::{
    blur::{BlurChain, RegionUpdate},
    geom::Rect,
    gpu::Gpu,
    params::GLASS_UNIFORM_BYTES,
};

use super::{
    encode::texture_view,
    item::{DestBinding, GlassGpu, GlassKey, GlassSetup},
    plan::{GlassPlan, Source},
    GlassItem, PrepareStats, Scene,
};

impl Scene {
    /// Reuses `old` when its textures still fit; moves or resizes its blur chain in place when
    /// only the draw rect changed and the chain's reserve holds it; otherwise builds the blur
    /// chain or snapshot the plan asks for. `reserve` is the item's `Scene::reserve_glass`.
    /// Returns the state and whether its uniforms must be written (new buffers, or a moved
    /// blur region).
    pub(super) fn build_glass(
        &self,
        gpu: &Gpu,
        glass: &GlassItem,
        glass_plan: GlassPlan,
        reserve: [u32; 2],
        old: Option<Box<GlassGpu>>,
        stats: &mut PrepareStats,
    ) -> (Box<GlassGpu>, bool) {
        let setup = GlassSetup::new(glass, self.canvas);
        let key = GlassKey {
            epoch: self.epoch,
            rect: setup.rect,
            sigma_bits: setup.sigma.to_bits(),
            decimation: setup.decimation,
            source: glass_plan.source,
            snapshot: (glass_plan.source == Source::Snapshot).then_some(setup.footprint),
        };
        // The reserve never goes below the rect, and never beyond the canvas: a blur region
        // larger than its source cannot be read.
        let reserve = [
            reserve[0].min(self.canvas[0]).max(setup.rect.w),
            reserve[1].min(self.canvas[1]).max(setup.rect.h),
        ];
        // The reserve never shrinks: a rebuild for a larger rect keeps what the chain held.
        let held = old
            .as_ref()
            .filter(|state| state.key.same_chain(&key))
            .and_then(|state| state.blur.as_ref())
            .map_or([0, 0], BlurChain::reserve);
        let rebuilt = [reserve[0].max(held[0]), reserve[1].max(held[1])];
        let (mut state, mut fresh) = match old {
            Some(state) if state.key == key && state.fits(key.rect, reserve) => (state, false),
            Some(mut state)
                if state.key.same_chain(&key)
                    && state.blur.is_some()
                    && state.fits(key.rect, reserve) =>
            {
                // Only the draw rect changed: the chain's uniforms move, no texture is made.
                let chain = state.blur.as_mut().expect("checked by the guard");
                if matches!(
                    chain.set_region(gpu, key.rect),
                    RegionUpdate::Moved | RegionUpdate::Resized
                ) {
                    stats.buffers_written += chain.texture_count();
                    stats.blur_retargeted += 1;
                }
                state.blur_region = chain.output_region();
                state.key = key;
                (state, true)
            }
            _ => (Box::new(self.create_glass(gpu, key, rebuilt, stats)), true),
        };
        if glass_plan.to_work && self.separate_work() && state.work.is_none() {
            state.work = Some(self.dest_binding(&gpu.device, &state.source));
            stats.gpu_objects_created += 2;
            fresh = true;
        }
        (state, fresh)
    }

    pub(super) fn create_glass(
        &self,
        gpu: &Gpu,
        key: GlassKey,
        reserve: [u32; 2],
        stats: &mut PrepareStats,
    ) -> GlassGpu {
        let sigma = f32::from_bits(key.sigma_bits);
        let whole = Rect {
            x: 0,
            y: 0,
            w: self.canvas[0],
            h: self.canvas[1],
        };
        let mut blur = None;
        let mut snapshot = None;
        let (source, blur_region) = if sigma > 0.0 {
            // Canvas-sized sources (`B`, `T`, `W`), so equal pixels in give equal blur out.
            let from = match key.source {
                Source::Composite => self.composite_so_far().unwrap_or(&self.backdrop),
                Source::Backdrop | Source::Snapshot => &self.backdrop,
            };
            let chain = BlurChain::with_reserve(
                gpu,
                &self.pipelines.blur,
                from,
                key.rect,
                reserve,
                sigma,
                key.decimation,
            );
            stats.textures_created += chain.texture_count();
            stats.gpu_objects_created += chain.allocations();
            let out = (texture_view(chain.output()), chain.output_region());
            blur = Some(chain);
            out
        } else if let Some(footprint) = key.snapshot {
            let texture = gpu.target("glass snapshot", footprint.w, footprint.h);
            stats.textures_created += 1;
            stats.gpu_objects_created += 1;
            let out = (texture_view(&texture), footprint);
            snapshot = Some(texture);
            out
        } else {
            (texture_view(&self.backdrop), whole)
        };
        stats.gpu_objects_created += 2; // the destination's uniform buffer and bind group
        GlassGpu {
            key,
            blur,
            snapshot,
            target: self.dest_binding(&gpu.device, &source),
            work: None,
            source,
            blur_region,
            written_gen: u64::MAX,
        }
    }

    pub(super) fn dest_binding(
        &self,
        device: &wgpu::Device,
        source: &wgpu::TextureView,
    ) -> DestBinding {
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("glass uniforms"),
            size: GLASS_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // The write pipeline has an equal layout, so the same bind group serves both.
        let glass = &self.pipelines.glass_blend;
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glass"),
            layout: &glass.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&glass.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(source),
                },
            ],
        });
        DestBinding {
            uniforms,
            bind_group,
        }
    }

    /// One `write_buffer` per destination: the packed look with `origin = draw_rect.xy -
    /// destination origin`, as `GlassRenderer::update_uniforms` does for its own target.
    pub(super) fn write_glass_uniforms(
        &self,
        queue: &wgpu::Queue,
        glass: &GlassItem,
        state: &GlassGpu,
        stats: &mut PrepareStats,
    ) {
        let rect = glass.draw_rect();
        let write = |binding: &DestBinding, origin: [i32; 2], stats: &mut PrepareStats| {
            // The glass uniform, 208 bytes: `origin` is the draw rect's position in the
            // destination.
            let data = glass.params.pack(
                rect,
                [(rect.x - origin[0]) as f32, (rect.y - origin[1]) as f32],
                self.canvas,
                state.blur_region,
            );
            queue.write_buffer(&binding.uniforms, 0, bytemuck::cast_slice(&data));
            stats.buffers_written += 1;
        };
        write(&state.target, self.target.view().origin, stats);
        if let Some(work) = &state.work {
            write(work, [0, 0], stats);
        }
    }
}
