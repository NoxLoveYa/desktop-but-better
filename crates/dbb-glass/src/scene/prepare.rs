//! `Scene::prepare`: re-planning and everything it allocates or writes.

use crate::{
    blur::{BlurChain, RegionUpdate},
    content::{View, ViewBinding},
    geom::{is_empty, Rect},
    gpu::{Gpu, FORMAT},
    params::GLASS_UNIFORM_BYTES,
};

use super::{
    encode::{output_view, paint_view, pass_labels, texture_view},
    item::{
        in_order, plan_item, quad_params, CustomGpu, DestBinding, GlassGpu, GlassKey, GlassSetup,
        Item, ItemGpu, QuadGpu, Work,
    },
    plan::{self, GlassPlan, PlanItem, PlanMode, Source, Step},
    GlassItem, ItemKind, PrepareStats, Quad, Scene, SceneError, SceneOutput,
};

impl Scene {
    // ---- prepare ----

    /// Brings the GPU state up to date. Returns `true` when a frame must be drawn (call an
    /// `encode_*` method) and `false` when nothing changed. On an error nothing changed and
    /// the scene stays dirty, so fix the cause and call again.
    pub fn prepare(&mut self, gpu: &Gpu) -> Result<bool, SceneError> {
        self.stats = PrepareStats {
            passes: self.stats.passes,
            dependent_glass: self.stats.dependent_glass,
            work_region: self.stats.work_region,
            ..PrepareStats::default()
        };
        if !self.dirty.plan && !self.dirty.frame {
            return Ok(false);
        }
        if self.dirty.plan {
            self.replan(gpu)?;
            self.dirty.plan = false;
        } else {
            // A look-only change can still point a quad at an image that is gone (or is
            // another scene's): refuse it before anything is written, like a re-plan does.
            self.check_images(|item| item.uniforms_dirty)?;
            self.write_dirty_uniforms(gpu);
        }
        self.prepare_custom(gpu);
        self.dirty.frame = false;
        Ok(true)
    }

    /// Look values changed, nothing else: one uniform write per destination of each changed
    /// glass item, one write (and a new bind group for a new image) for a quad. An item
    /// outside the draw order keeps its flag until it is back in.
    fn write_dirty_uniforms(&mut self, gpu: &Gpu) {
        let mut items = std::mem::take(&mut self.items);
        let mut stats = self.stats;
        for item in items
            .iter_mut()
            .filter(|item| in_order(item) && item.uniforms_dirty)
        {
            match (&item.kind, &mut item.gpu) {
                (ItemKind::Glass(glass), ItemGpu::Glass(state)) => {
                    self.write_glass_uniforms(&gpu.queue, glass, state, &mut stats);
                    state.written_gen = self.uniform_gen;
                    item.uniforms_dirty = false;
                }
                (ItemKind::Quad(quad), ItemGpu::Quad(state)) => {
                    self.sync_quad(gpu, quad, state, true, &mut stats);
                    item.uniforms_dirty = false;
                }
                _ => {}
            }
        }
        self.items = items;
        self.stats = stats;
    }

    fn validate(&self) -> Result<(), SceneError> {
        if let SceneOutput::Composite { target } = &self.output {
            if [target.width(), target.height()] != self.canvas {
                return Err(SceneError::BadCompositeTarget(
                    "size differs from the canvas",
                ));
            }
            if target.format() != FORMAT {
                return Err(SceneError::BadCompositeTarget("format is not Rgba8Unorm"));
            }
            let needed = wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC;
            if !target.usage().contains(needed) {
                return Err(SceneError::BadCompositeTarget(
                    "needs RENDER_ATTACHMENT, TEXTURE_BINDING and COPY_SRC",
                ));
            }
        }
        for item in self.items.iter().filter(|item| in_order(item)) {
            match &item.kind {
                ItemKind::Glass(glass) => {
                    let rect = glass.draw_rect();
                    if is_empty(rect) {
                        return Err(SceneError::GlassEmpty { id: item.id });
                    }
                    let inside = rect.x >= 0
                        && rect.y >= 0
                        && i64::from(rect.x) + i64::from(rect.w) <= i64::from(self.canvas[0])
                        && i64::from(rect.y) + i64::from(rect.h) <= i64::from(self.canvas[1]);
                    if !inside {
                        return Err(SceneError::GlassOutsideCanvas { id: item.id });
                    }
                }
                ItemKind::Quad(_) | ItemKind::Custom(_) => {}
            }
        }
        self.check_images(|_| true)
    }

    /// `UnknownImage` for the first quad in the draw order, among those `wanted` selects,
    /// that references an image this scene does not hold.
    fn check_images(&self, wanted: impl Fn(&Item) -> bool) -> Result<(), SceneError> {
        for item in self
            .items
            .iter()
            .filter(|item| in_order(item) && wanted(item))
        {
            if let ItemKind::Quad(quad) = &item.kind {
                if let Some(id) = quad.image.filter(|&id| self.image(id).is_none()) {
                    return Err(SceneError::UnknownImage { id });
                }
            }
        }
        Ok(())
    }

    fn plan_mode(&self) -> PlanMode {
        match &self.output {
            SceneOutput::Composite { .. } => PlanMode::Composite,
            SceneOutput::Layer { clear, .. } => PlanMode::Layer {
                clear_transparent: *clear == wgpu::Color::TRANSPARENT,
            },
        }
    }

    /// Layer mode with a layer that does not start at the canvas origin: `W` is canvas-sized,
    /// so a glass item needs a second uniform (origin) for it.
    pub(super) fn separate_work(&self) -> bool {
        matches!(&self.output, SceneOutput::Layer { origin, .. } if *origin != [0, 0])
    }

    fn replan(&mut self, gpu: &Gpu) -> Result<(), SceneError> {
        self.validate()?;
        let canvas = self.canvas;
        let mut planned: Vec<PlanItem> = self
            .items
            .iter()
            .filter_map(|item| plan_item(item, canvas))
            .collect();
        plan::sort_items(&mut planned);
        self.plan = plan::plan(canvas, self.plan_mode(), &planned);
        self.stats.replanned = true;

        let view = output_view(&self.output);
        if self.target.view() != view {
            self.target.set_view(&gpu.queue, view);
            self.stats.buffers_written += 1;
        }
        self.ensure_work(gpu);

        let mut items = std::mem::take(&mut self.items);
        let mut stats = self.stats;
        for item in items.iter_mut().filter(|item| in_order(item)) {
            self.refresh_item(gpu, item, &mut stats);
        }
        self.items = items;

        stats.passes = self.plan.pass_count() as u32;
        stats.dependent_glass = self
            .plan
            .glass
            .iter()
            .filter(|g| g.source != Source::Backdrop)
            .count() as u32;
        stats.work_region = self.plan.work_region;
        self.stats = stats;
        self.passes = pass_labels(&self.plan);
        Ok(())
    }

    /// Layer mode with a dependent glass: `W` exists, is canvas-sized and its blit reads the
    /// current backdrop. `W` is kept when it is not needed any more.
    fn ensure_work(&mut self, gpu: &Gpu) {
        let needed =
            matches!(self.output, SceneOutput::Layer { .. }) && self.plan.work_region.is_some();
        if !needed {
            return;
        }
        let canvas = self.canvas;
        let backdrop_view = texture_view(&self.backdrop);
        let fits = self
            .work
            .as_ref()
            .is_some_and(|w| [w.texture.width(), w.texture.height()] == canvas);
        if !fits {
            let texture = gpu.target("scene work", canvas[0], canvas[1]);
            let binding = ViewBinding::new(
                &self.pipelines.content,
                &gpu.device,
                View {
                    origin: [0, 0],
                    size: canvas,
                },
            );
            self.work = Some(Work {
                view: texture_view(&texture),
                texture,
                binding,
                blit: self.pipelines.blit.bind(&gpu.device, &backdrop_view),
                blit_epoch: self.epoch,
            });
            self.stats.textures_created += 1;
            self.stats.work_allocated = true;
        }
        if let Some(work) = self.work.as_mut() {
            if work.blit_epoch != self.epoch {
                work.blit = self.pipelines.blit.bind(&gpu.device, &backdrop_view);
                work.blit_epoch = self.epoch;
            }
        }
    }

    /// The texture a dependent glass reads: `T` in Composite mode, `W` in Layer mode.
    pub(super) fn composite_so_far(&self) -> Option<&wgpu::Texture> {
        match &self.output {
            SceneOutput::Composite { target } => Some(target),
            SceneOutput::Layer { .. } => self.work.as_ref().map(|w| &w.texture),
        }
    }

    // ---- per-item GPU state ----

    fn refresh_item(&self, gpu: &Gpu, item: &mut Item, stats: &mut PrepareStats) {
        let Item {
            id,
            kind,
            gpu: slot,
            uniforms_dirty,
            reserve,
            ..
        } = item;
        match kind {
            ItemKind::Glass(glass) => {
                let Some(glass_plan) = self.plan.glass_plan(*id).copied() else {
                    return;
                };
                let old = match std::mem::replace(slot, ItemGpu::None) {
                    ItemGpu::Glass(state) => Some(*state),
                    _ => None,
                };
                let (mut state, fresh) =
                    self.build_glass(gpu, glass, glass_plan, *reserve, old, stats);
                if fresh || *uniforms_dirty || state.written_gen != self.uniform_gen {
                    self.write_glass_uniforms(&gpu.queue, glass, &state, stats);
                    state.written_gen = self.uniform_gen;
                }
                *uniforms_dirty = false;
                *slot = ItemGpu::Glass(Box::new(state));
            }
            ItemKind::Quad(quad) => {
                let (mut state, fresh) = match std::mem::replace(slot, ItemGpu::None) {
                    ItemGpu::Quad(state) => (*state, false),
                    _ => (self.create_quad(gpu, quad), true),
                };
                self.sync_quad(gpu, quad, &mut state, fresh || *uniforms_dirty, stats);
                *uniforms_dirty = false;
                *slot = ItemGpu::Quad(Box::new(state));
            }
            ItemKind::Custom(custom) => {
                *slot = ItemGpu::Custom(CustomGpu {
                    bounds: custom.bounds(),
                });
            }
        }
    }

    /// A quad binding bound to the quad's image (or the white texture), uniform not yet
    /// written.
    fn create_quad(&self, gpu: &Gpu, quad: &Quad) -> QuadGpu {
        let entry = quad.image.and_then(|id| self.image(id));
        QuadGpu {
            binding: self
                .pipelines
                .content
                .quad_binding(&gpu.device, entry.map(|e| &e.image)),
            image: entry.map(|e| (e.id, e.version)),
        }
    }

    /// Brings a quad binding up to date: a new bind group when the image or its pixels
    /// changed, then one uniform write when that happened or `write` is set.
    fn sync_quad(
        &self,
        gpu: &Gpu,
        quad: &Quad,
        state: &mut QuadGpu,
        write: bool,
        stats: &mut PrepareStats,
    ) {
        let entry = quad.image.and_then(|id| self.image(id));
        let wanted = entry.map(|e| (e.id, e.version));
        let mut write = write;
        if state.image != wanted {
            state.binding.set_image(
                &self.pipelines.content,
                &gpu.device,
                entry.map(|e| &e.image),
            );
            state.image = wanted;
            write = true;
        }
        if write {
            state.binding.write(&gpu.queue, &quad_params(quad));
            stats.buffers_written += 1;
        }
    }

    /// Calls `prepare` of every custom item in the draw order with the destinations it is
    /// painted into: the output target, and `W` when a work pass draws it.
    fn prepare_custom(&mut self, gpu: &Gpu) {
        let mut items = std::mem::take(&mut self.items);
        let target = self.target.view();
        let work_view = View {
            origin: [0, 0],
            size: self.canvas,
        };
        for item in items.iter_mut().filter(|item| in_order(item)) {
            let (ItemKind::Custom(custom), ItemGpu::Custom(planned)) = (&mut item.kind, &item.gpu)
            else {
                continue;
            };
            let in_work = self.plan.steps.iter().any(
                |step| matches!(step, Step::WorkPass { draws, .. } if draws.contains(&item.id)),
            );
            let mut views = vec![paint_view(target, planned.bounds, None)];
            if in_work {
                views.push(paint_view(work_view, planned.bounds, self.plan.work_region));
            }
            if custom.prepare(gpu, &views) {
                self.stats.custom_updated += 1;
            }
        }
        self.items = items;
    }

    /// Reuses `old` when its textures still fit; moves or resizes its blur chain in place when
    /// only the draw rect changed and the chain's reserve holds it; otherwise builds the blur
    /// chain or snapshot the plan asks for. `reserve` is the item's `Scene::reserve_glass`.
    /// Returns the state and whether its uniforms must be written (new buffers, or a moved
    /// blur region).
    fn build_glass(
        &self,
        gpu: &Gpu,
        glass: &GlassItem,
        glass_plan: GlassPlan,
        reserve: [u32; 2],
        old: Option<GlassGpu>,
        stats: &mut PrepareStats,
    ) -> (GlassGpu, bool) {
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
            _ => (self.create_glass(gpu, key, rebuilt, stats), true),
        };
        if glass_plan.to_work && self.separate_work() && state.work.is_none() {
            state.work = Some(self.dest_binding(&gpu.device, &state.source));
            stats.gpu_objects_created += 2;
            fresh = true;
        }
        (state, fresh)
    }

    fn create_glass(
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

    fn dest_binding(&self, device: &wgpu::Device, source: &wgpu::TextureView) -> DestBinding {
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
    fn write_glass_uniforms(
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
