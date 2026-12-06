//! Recording a frame: the destination views, pass labels and the encode of every planned step.

use crate::{
    content::View,
    geom::{intersect, Rect},
    gpu::timestamp_writes,
};

use super::{
    item::{quad_pixel_bounds, Dest, GlassGpu, ItemGpu},
    plan::{ItemId, Plan, Step},
    GlassItem, ItemKind, PaintView, PassLabel, Scene, SceneOutput,
};

pub(super) fn output_view(output: &SceneOutput) -> View {
    match output {
        SceneOutput::Composite { target } => View {
            origin: [0, 0],
            size: [target.width(), target.height()],
        },
        SceneOutput::Layer { origin, size, .. } => View {
            origin: *origin,
            size: *size,
        },
    }
}

pub(super) fn composite_view_of(output: &SceneOutput) -> Option<wgpu::TextureView> {
    match output {
        SceneOutput::Composite { target } => {
            Some(target.create_view(&wgpu::TextureViewDescriptor::default()))
        }
        SceneOutput::Layer { .. } => None,
    }
}

/// `bounds` clipped to the destination `view` and to `region`, in canvas pixels.
fn clip(view: View, bounds: Rect, region: Option<Rect>) -> Option<Rect> {
    let bounds = match region {
        Some(region) => intersect(bounds, region)?,
        None => bounds,
    };
    intersect(
        bounds,
        Rect {
            x: view.origin[0],
            y: view.origin[1],
            w: view.size[0],
            h: view.size[1],
        },
    )
}

pub(super) fn paint_view(view: View, bounds: Rect, region: Option<Rect>) -> PaintView {
    PaintView {
        origin: view.origin,
        size: view.size,
        scissor: clip(view, bounds, region).unwrap_or(Rect {
            x: bounds.x,
            y: bounds.y,
            w: 0,
            h: 0,
        }),
    }
}

pub(super) fn texture_view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

pub(super) fn pass_labels(plan: &Plan) -> Vec<PassLabel> {
    let ordinal = |id: ItemId| plan.glass.iter().position(|g| g.id == id).unwrap_or(0);
    let mut labels = Vec::with_capacity(plan.pass_count());
    for step in &plan.steps {
        match step {
            Step::Blur { glass } => {
                let n = ordinal(*glass);
                labels.push(format!("blur H #{n}"));
                labels.push(format!("blur V #{n}"));
            }
            Step::Snapshot { .. } => {}
            Step::WorkPass { .. } => labels.push("work".to_string()),
            Step::TargetPass { .. } => labels.push("target".to_string()),
        }
    }
    labels
}

impl Scene {
    /// What each pass of [`passes`](Scene::passes) draws now, one text per label: its size in
    /// pixels, and for a decimated blur the decimation and the downsample pass folded into the
    /// horizontal one. For the traces; built on each call, so never per frame.
    pub fn pass_sizes(&self) -> Vec<String> {
        let size = |s: [u32; 2]| format!("{}x{}", s[0], s[1]);
        let mut out = Vec::with_capacity(self.plan.pass_count());
        for step in &self.plan.steps {
            match step {
                Step::Blur { glass } => {
                    let chain = self.glass_gpu(*glass).and_then(|g| g.blur.as_ref());
                    let Some(sizes) = chain.map(|c| c.pass_sizes()) else {
                        out.extend(["no chain".to_string(), "no chain".to_string()]);
                        continue;
                    };
                    let scale = match sizes.decimation {
                        1 => String::new(),
                        d => format!(" 1/{d}"),
                    };
                    let down = sizes
                        .downsample
                        .map_or(String::new(), |d| format!(" +down {}", size(d)));
                    out.push(format!("{}{scale}{down}", size(sizes.horizontal)));
                    out.push(format!("{}{scale}", size(sizes.vertical)));
                }
                Step::Snapshot { .. } => {}
                Step::WorkPass { .. } => out.push(
                    self.plan
                        .work_region
                        .map_or("no region".to_string(), |r| size([r.w, r.h])),
                ),
                Step::TargetPass { .. } => out.push(size(output_view(&self.output).size)),
            }
        }
        out
    }

    /// Records a frame onto the registered Composite target, which holds the backdrop on
    /// entry. Call after a `prepare` that returned `true`. `ts` is a query set and the first
    /// slot: the `n`-th render pass writes slots `2n` and `2n + 1` from there.
    ///
    /// # Panics
    /// When the scene output is not `SceneOutput::Composite`.
    pub fn encode_composite(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        ts: Option<(&wgpu::QuerySet, u32)>,
    ) {
        let Some(view) = &self.composite_view else {
            panic!("encode_composite needs SceneOutput::Composite");
        };
        self.encode(encoder, view, ts);
    }

    /// Records a frame into `target`, a view of the layer texture, cleared first. Same
    /// contract as `encode_composite`.
    ///
    /// # Panics
    /// When the scene output is not `SceneOutput::Layer`.
    pub fn encode_layer(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        ts: Option<(&wgpu::QuerySet, u32)>,
    ) {
        assert!(
            matches!(self.output, SceneOutput::Layer { .. }),
            "encode_layer needs SceneOutput::Layer"
        );
        self.encode(encoder, target, ts);
    }

    fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        ts: Option<(&wgpu::QuerySet, u32)>,
    ) {
        // Index of the next render pass; slots `2n` and `2n + 1` belong to it.
        let mut n = 0u32;
        for step in &self.plan.steps {
            match step {
                Step::Blur { glass } => {
                    if let Some(chain) = self.glass_gpu(*glass).and_then(|g| g.blur.as_ref()) {
                        chain.encode(encoder, ts.map(|(queries, base)| (queries, base + 2 * n)));
                    }
                    n += 2;
                }
                Step::Snapshot { glass } => self.encode_snapshot(encoder, *glass),
                Step::WorkPass { blit, draws } => {
                    if let (Some(work), Some(region)) = (&self.work, self.plan.work_region) {
                        let mut pass = begin_pass(
                            encoder,
                            "scene work",
                            &work.view,
                            wgpu::LoadOp::Load,
                            timestamp_writes(ts, n),
                        );
                        if *blit {
                            self.pipelines
                                .blit
                                .draw(&mut pass, &work.binding, &work.blit, region);
                        }
                        for id in draws {
                            self.draw_item(&mut pass, *id, Dest::Work(region));
                        }
                    }
                    n += 1;
                }
                Step::TargetPass { clear, draws } => {
                    let load = match (&self.output, clear) {
                        (SceneOutput::Layer { clear: colour, .. }, true) => {
                            wgpu::LoadOp::Clear(*colour)
                        }
                        _ => wgpu::LoadOp::Load,
                    };
                    let mut pass = begin_pass(
                        encoder,
                        "scene target",
                        target,
                        load,
                        timestamp_writes(ts, n),
                    );
                    for id in draws {
                        self.draw_item(&mut pass, *id, Dest::Target);
                    }
                    n += 1;
                }
            }
        }
    }

    fn glass_gpu(&self, id: ItemId) -> Option<&GlassGpu> {
        match &self.item(id)?.gpu {
            ItemGpu::Glass(state) => Some(state),
            _ => None,
        }
    }

    /// Copies the composite so far over the footprint of an unblurred dependent glass.
    fn encode_snapshot(&self, encoder: &mut wgpu::CommandEncoder, id: ItemId) {
        let Some(state) = self.glass_gpu(id) else {
            return;
        };
        let (Some(texture), Some(footprint), Some(source)) =
            (&state.snapshot, state.key.snapshot, self.composite_so_far())
        else {
            return;
        };
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: source,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: footprint.x as u32,
                    y: footprint.y as u32,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            texture.as_image_copy(),
            wgpu::Extent3d {
                width: footprint.w,
                height: footprint.h,
                depth_or_array_layers: 1,
            },
        );
    }

    /// Records the draw of one item into a pass on `dest`.
    fn draw_item(&self, pass: &mut wgpu::RenderPass<'_>, id: ItemId, dest: Dest) {
        let Some(item) = self.item(id) else {
            return;
        };
        match (&item.kind, &item.gpu) {
            (ItemKind::Glass(glass), _) => self.draw_glass(pass, glass, &item.gpu, id, dest),
            (ItemKind::Quad(quad), ItemGpu::Quad(state)) => {
                let (view, bounds) = match dest {
                    Dest::Target => (&self.target, Some(quad_pixel_bounds(quad))),
                    Dest::Work(region) => match &self.work {
                        Some(work) => (&work.binding, intersect(quad_pixel_bounds(quad), region)),
                        None => return,
                    },
                };
                let Some(bounds) = bounds.filter(|&b| view.view().scissor(b).is_some()) else {
                    return;
                };
                reset_viewport(pass, view.view());
                self.pipelines
                    .content
                    .draw(pass, view, &state.binding, bounds);
            }
            (ItemKind::Custom(custom), ItemGpu::Custom(planned)) => {
                let (view, region, index) = match dest {
                    Dest::Target => (self.target.view(), None, 0),
                    Dest::Work(region) => match &self.work {
                        Some(work) => (work.binding.view(), Some(region), 1),
                        None => return,
                    },
                };
                let Some(scissor) =
                    clip(view, planned.bounds, region).and_then(|b| view.scissor(b))
                else {
                    return;
                };
                reset_viewport(pass, view);
                pass.set_scissor_rect(scissor[0], scissor[1], scissor[2], scissor[3]);
                custom.paint(pass, index);
            }
            _ => {}
        }
    }

    /// One glass draw: viewport = draw rect in destination pixels (so the shader sees the
    /// same fragment coordinates as in a `GlassRenderer` frame), scissor = draw rect clipped
    /// to the destination (and to `D` in `W`).
    fn draw_glass(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        glass: &GlassItem,
        slot: &ItemGpu,
        id: ItemId,
        dest: Dest,
    ) {
        let (ItemGpu::Glass(state), Some(glass_plan)) = (slot, self.plan.glass_plan(id)) else {
            return;
        };
        let rect = glass.draw_rect();
        let (view, bounds, pipeline, binding) = match dest {
            Dest::Work(region) => {
                let (Some(work), Some(bounds)) = (&self.work, intersect(rect, region)) else {
                    return;
                };
                let binding = match (&state.work, self.separate_work()) {
                    (Some(separate), true) => separate,
                    _ => &state.target,
                };
                (
                    work.binding.view(),
                    bounds,
                    &self.pipelines.glass_blend,
                    binding,
                )
            }
            Dest::Target => {
                let pipeline = if glass_plan.write_target {
                    &self.pipelines.glass_write
                } else {
                    &self.pipelines.glass_blend
                };
                (self.target.view(), rect, pipeline, &state.target)
            }
        };
        let Some(scissor) = view.scissor(bounds) else {
            return;
        };
        pass.set_viewport(
            (rect.x - view.origin[0]) as f32,
            (rect.y - view.origin[1]) as f32,
            rect.w as f32,
            rect.h as f32,
            0.0,
            1.0,
        );
        pass.set_scissor_rect(scissor[0], scissor[1], scissor[2], scissor[3]);
        pass.set_pipeline(&pipeline.pipeline);
        pass.set_bind_group(0, &binding.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// A glass draw leaves its own viewport set; content draws use the whole destination.
fn reset_viewport(pass: &mut wgpu::RenderPass<'_>, view: View) {
    pass.set_viewport(0.0, 0.0, view.size[0] as f32, view.size[1] as f32, 0.0, 1.0);
}

fn begin_pass<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    label: &str,
    view: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
    timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
) -> wgpu::RenderPass<'e> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: timestamps,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}
