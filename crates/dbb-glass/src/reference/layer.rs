//! The reference canvas as a premultiplied layer, for a transparent window.

use super::{RefParams, ReferenceRenderer};
use crate::{
    geom::Rect,
    gpu::{timestamp_writes, Gpu, FORMAT},
};

/// Pipeline of the canvas -> premultiplied layer adapter.
#[derive(Clone)]
pub struct ReferenceLayerPipeline {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
}

impl ReferenceLayerPipeline {
    /// Compiles `reference_layer.wgsl` and builds the pipeline. Do this once per device.
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("reference layer"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../../shaders/reference_layer.wgsl").into(),
            ),
        });
        let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("reference layer layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                texture_entry(1),
                texture_entry(2),
            ],
        });
        let blend = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("reference layer"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("reference layer"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vert_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("frag_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: FORMAT,
                    blend: Some(wgpu::BlendState {
                        color: blend,
                        alpha: blend,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self { layout, pipeline }
    }
}

/// Draws the reference canvas as a premultiplied layer at the canvas position of the
/// render target (src-over onto whatever the target already holds).
pub struct ReferenceLayer {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    uniforms: wgpu::Buffer,
    rect: Rect,
}

impl ReferenceLayer {
    /// A layer that draws `renderer`'s canvas over `backdrop`. `debug_outline` outlines the
    /// canvas rect in magenta.
    pub fn new(
        gpu: &Gpu,
        shared: &ReferenceLayerPipeline,
        renderer: &ReferenceRenderer,
        backdrop: &wgpu::Texture,
        params: &RefParams,
        debug_outline: bool,
    ) -> Self {
        let uniforms = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("reference layer uniforms"),
            size: 48,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let canvas_view = renderer
            .canvas
            .create_view(&wgpu::TextureViewDescriptor::default());
        let backdrop_view = backdrop.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("reference layer"),
            layout: &shared.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&canvas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&backdrop_view),
                },
            ],
        });
        let layer = Self {
            pipeline: shared.pipeline.clone(),
            bind_group,
            uniforms,
            rect: renderer.rect,
        };
        layer.set_params(&gpu.queue, params, debug_outline);
        layer
    }

    /// Live update of the look parameters and the debug outline: one uniform write.
    pub fn set_params(&self, queue: &wgpu::Queue, params: &RefParams, debug_outline: bool) {
        let r = self.rect;
        let data: [f32; 12] = [
            r.x as f32,
            r.y as f32,
            r.w as f32,
            r.h as f32,
            r.x as f32,
            r.y as f32,
            if debug_outline { 1.0 } else { 0.0 },
            0.0,
            params.width,
            params.height,
            params.radius,
            params.sharp,
        ];
        queue.write_buffer(&self.uniforms, 0, bytemuck::cast_slice(&data));
    }

    /// Src-over onto the target (loaded as-is); viewport and scissor are the canvas rect.
    pub fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        ts: Option<(&wgpu::QuerySet, u32)>,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("reference layer"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: timestamp_writes(ts, 1),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let r = self.rect;
        pass.set_viewport(r.x as f32, r.y as f32, r.w as f32, r.h as f32, 0.0, 1.0);
        pass.set_scissor_rect(r.x as u32, r.y as u32, r.w, r.h);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}
