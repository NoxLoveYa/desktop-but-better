// Derived from https://github.com/arya3d/liquid-glass-webgpu (src/GlassRenderer.ts),
// Copyright (c) 2026 arya3d, MIT License. See THIRD_PARTY_NOTICES.md at the repo root.

//! Faithful port of the reference renderer: the shader runs on a canvas that is exactly
//! the glass box (as in the web demo), into its own texture, which is then copied onto
//! the backdrop image. Behind the `reference` feature, off by default: the bars never draw
//! the original look; the tools use it to compare looks.
//!
//! [`ReferenceLayer`] (in `layer`) is an adapter for a transparent window: it turns that
//! canvas into a premultiplied layer (`reference_layer.wgsl`), so the original look can be
//! shown in the same live path as the reworked one.
//!
//! * `mod.rs`: [`ReferencePipeline`] and [`ReferenceRenderer`] (MIT-derived).
//! * `layer`: [`ReferenceLayerPipeline`] and [`ReferenceLayer`].
//! * `params`: [`RefParams`] and its uniform packing (MIT-derived).

use wgpu::util::DeviceExt;

mod layer;
mod params;

use crate::{
    geom::Rect,
    gpu::{
        clamp_linear_sampler, fullscreen_pipeline, pass_bind_group_layout, timestamp_writes, Gpu,
    },
    params::{GLASS_H, GLASS_W},
};

pub use self::layer::{ReferenceLayer, ReferenceLayerPipeline};
pub use self::params::RefParams;

/// Shader module, layout, sampler and pipeline of the reference canvas pass.
#[derive(Clone)]
pub struct ReferencePipeline {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
}

impl ReferencePipeline {
    /// Compiles `reference.wgsl` and builds the pipeline. Do this once per device.
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("reference glass"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/reference.wgsl").into()),
        });
        let layout = pass_bind_group_layout(device, "reference layout");
        let pipeline = fullscreen_pipeline(device, "reference glass", &module, &layout, None);
        Self {
            layout,
            pipeline,
            sampler: clamp_linear_sampler(device),
        }
    }
}

/// The reference glass: draws into its own canvas texture (the glass box, no margin), which
/// [`copy_onto`](Self::copy_onto) places on an image or [`ReferenceLayer`] reads.
pub struct ReferenceRenderer {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    pub(super) canvas: wgpu::Texture,
    canvas_view: wgpu::TextureView,
    /// Where the canvas sits on the backdrop.
    pub rect: Rect,
    uniforms: wgpu::Buffer,
}

impl ReferenceRenderer {
    /// A 400x160 canvas ([`GLASS_W`] by [`GLASS_H`]) centred on `centre`, over `backdrop`.
    pub fn new(gpu: &Gpu, backdrop: &wgpu::Texture, centre: [i32; 2], params: &RefParams) -> Self {
        let shared = ReferencePipeline::new(&gpu.device);
        Self::with_pipeline(gpu, &shared, backdrop, centre, [GLASS_W, GLASS_H], params)
    }

    /// Canvas of `size` pixels centred on `centre`, reusing a built pipeline.
    pub fn with_pipeline(
        gpu: &Gpu,
        shared: &ReferencePipeline,
        backdrop: &wgpu::Texture,
        centre: [i32; 2],
        size: [u32; 2],
        params: &RefParams,
    ) -> Self {
        let device = &gpu.device;
        let rect = Rect {
            x: centre[0] - (size[0] / 2) as i32,
            y: centre[1] - (size[1] / 2) as i32,
            w: size[0],
            h: size[1],
        };
        let uniforms = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("reference uniforms"),
            contents: bytemuck::cast_slice(&params.pack(rect)),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let backdrop_view = backdrop.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("reference"),
            layout: &shared.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&shared.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&backdrop_view),
                },
            ],
        });
        let canvas = gpu.target("reference canvas", rect.w, rect.h);
        Self {
            pipeline: shared.pipeline.clone(),
            bind_group,
            canvas_view: canvas.create_view(&wgpu::TextureViewDescriptor::default()),
            canvas,
            rect,
            uniforms,
        }
    }

    /// Live update of the look parameters (the canvas size is fixed at construction).
    pub fn set_params(&self, queue: &wgpu::Queue, params: &RefParams) {
        queue.write_buffer(
            &self.uniforms,
            0,
            bytemuck::cast_slice(&params.pack(self.rect)),
        );
    }

    /// Records the canvas pass. `ts` is a query set and the first slot, as for
    /// [`GlassRenderer::encode`](crate::GlassRenderer::encode).
    pub fn encode(&self, encoder: &mut wgpu::CommandEncoder, ts: Option<(&wgpu::QuerySet, u32)>) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("reference glass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.canvas_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: timestamp_writes(ts, 0),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        // The reference shader emits two triangles; a fullscreen triangle would be the
        // same coverage, but 6 vertices keeps the draw identical to the original.
        pass.draw(0..6, 0..1);
    }

    /// Copies the canvas onto `output` at the glass position.
    pub fn copy_onto(&self, encoder: &mut wgpu::CommandEncoder, output: &wgpu::Texture) {
        encoder.copy_texture_to_texture(
            self.canvas.as_image_copy(),
            wgpu::TexelCopyTextureInfo {
                texture: output,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: self.rect.x as u32,
                    y: self.rect.y as u32,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: self.rect.w,
                height: self.rect.h,
                depth_or_array_layers: 1,
            },
        );
    }
}
