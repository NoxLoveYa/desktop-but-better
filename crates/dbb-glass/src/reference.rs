//! Faithful port of the reference renderer: the shader runs on a canvas that is exactly
//! the glass box (as in the web demo), into its own texture, which is then copied onto
//! the backdrop image.
//!
//! `ReferenceLayer` is an adapter for a transparent window: it turns that canvas into a
//! premultiplied layer (`reference_layer.wgsl`), so the original look can be shown in the
//! same live path as the reworked one.

use wgpu::util::DeviceExt;

use crate::{
    gpu::{
        clamp_linear_sampler, fullscreen_pipeline, pass_bind_group_layout, timestamp_writes, Gpu,
        Rect, FORMAT,
    },
    params::{RefParams, GLASS_H, GLASS_W},
};

/// Shader module, layout, sampler and pipeline of the reference canvas pass.
#[derive(Clone)]
pub struct ReferencePipeline {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
}

impl ReferencePipeline {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("reference glass"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/reference.wgsl").into()),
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

pub struct ReferenceRenderer {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    canvas: wgpu::Texture,
    canvas_view: wgpu::TextureView,
    pub rect: Rect,
    uniforms: wgpu::Buffer,
}

impl ReferenceRenderer {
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

/// Pipeline of the canvas -> premultiplied layer adapter.
#[derive(Clone)]
pub struct ReferenceLayerPipeline {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
}

impl ReferenceLayerPipeline {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("reference layer"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../shaders/reference_layer.wgsl").into(),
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
