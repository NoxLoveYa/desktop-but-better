//! The content (quad) and blit pipelines: shaders, bind group layouts, draw calls.

use wgpu::util::DeviceExt;

use super::{ContentImage, QuadBinding, ViewBinding, QUAD_UNIFORM_SIZE};
use crate::{
    arena::{UniformArena, UniformSlot},
    geom::Rect,
    gpu::{clamp_linear_sampler, pass_bind_group_layout, FORMAT},
};

fn view_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("content view layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    })
}

/// A fullscreen-triangle pipeline with two bind groups and one `FORMAT` colour target.
fn two_group_pipeline(
    device: &wgpu::Device,
    label: &str,
    module: &wgpu::ShaderModule,
    layouts: [&wgpu::BindGroupLayout; 2],
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(layouts[0]), Some(layouts[1])],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vert_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("frag_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: FORMAT,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn set_scissor(pass: &mut wgpu::RenderPass<'_>, scissor: [u32; 4]) {
    pass.set_scissor_rect(scissor[0], scissor[1], scissor[2], scissor[3]);
}

/// Draws [`QuadParams`](super::QuadParams) items: premultiplied src-over onto a `FORMAT` target.
#[derive(Clone)]
pub struct ContentPipeline {
    pub(super) view_layout: wgpu::BindGroupLayout,
    quad_layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    /// Shared 1x1 white texture bound when a quad has no image.
    white: wgpu::TextureView,
    /// Where the quads' uniforms live, and the queue a quad binding made outside a batch is uploaded with.
    arena: UniformArena,
    queue: wgpu::Queue,
}

impl ContentPipeline {
    /// The queue fills the shared 1x1 white texture, and uploads the uniform of a new quad binding.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        Self::with_arena(device, queue, &UniformArena::new(device))
    }

    /// [`new`](Self::new) with the quads' uniforms in `arena`, which a scene shares between its pipelines.
    pub(crate) fn with_arena(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        arena: &UniformArena,
    ) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("content"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/content.wgsl").into()),
        });
        let view_layout = view_bind_group_layout(device);
        let quad_layout = pass_bind_group_layout(device, "content quad layout");
        let over = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        let pipeline = two_group_pipeline(
            device,
            "content",
            &module,
            [&view_layout, &quad_layout],
            Some(wgpu::BlendState {
                color: over,
                alpha: over,
            }),
        );
        let white = device
            .create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some("content white 1x1"),
                    size: wgpu::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: FORMAT,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &[255, 255, 255, 255],
            )
            .create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            view_layout,
            quad_layout,
            pipeline,
            sampler: clamp_linear_sampler(device),
            white,
            arena: arena.clone(),
            queue: queue.clone(),
        }
    }

    pub(super) fn quad_bind_group(
        &self,
        device: &wgpu::Device,
        uniforms: &UniformSlot,
        image: Option<&ContentImage>,
    ) -> wgpu::BindGroup {
        let view = image.map_or(&self.white, |i| &i.view);
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("content quad"),
            layout: &self.quad_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(view),
                },
            ],
        })
    }

    /// A zeroed quad uniform (draws nothing until `QuadBinding::write`) bound to `image`,
    /// or to the white texture for `None`.
    pub fn quad_binding(&self, device: &wgpu::Device, image: Option<&ContentImage>) -> QuadBinding {
        let uniforms = self.arena.alloc(&self.queue, QUAD_UNIFORM_SIZE, &[]);
        let bind_group = self.quad_bind_group(device, &uniforms, image);
        QuadBinding {
            uniforms,
            bind_group,
            textured: image.is_some(),
        }
    }

    /// Records one quad draw into `pass`, whose target is the destination described by
    /// `view`. `bounds` is in canvas pixels (see [`quad_bounds`](super::quad_bounds); intersect it with any
    /// work region first). The scissor is `bounds` clipped to the destination, so a quad
    /// that sticks out of the target is clipped, never a wgpu error. Returns false, and
    /// records nothing, when no pixel is left. Sets the pipeline, both bind groups and the
    /// scissor; the pass keeps no other state from this call.
    pub fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        view: &ViewBinding,
        quad: &QuadBinding,
        bounds: Rect,
    ) -> bool {
        let Some(scissor) = view.view.scissor(bounds) else {
            return false;
        };
        set_scissor(pass, scissor);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &view.bind_group, &[]);
        pass.set_bind_group(1, &quad.bind_group, &[]);
        pass.draw(0..3, 0..1);
        true
    }
}

/// The source of a blit: a texture of any 8-bit format, read with `textureLoad`.
pub struct BlitBinding {
    bind_group: wgpu::BindGroup,
}

/// Copies a backdrop texture into a `FORMAT` target pixel for pixel, alpha forced to 1.
/// Exact for any 8-bit source format (a `Bgra8Unorm` capture included).
#[derive(Clone)]
pub struct BlitPipeline {
    source_layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
}

impl BlitPipeline {
    /// Shares the view layout of `content`, so one [`ViewBinding`] serves both pipelines.
    pub fn new(device: &wgpu::Device, content: &ContentPipeline) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("blit"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/blit.wgsl").into()),
        });
        let source_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("blit source layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let pipeline = two_group_pipeline(
            device,
            "blit",
            &module,
            [&content.view_layout, &source_layout],
            None,
        );
        Self {
            source_layout,
            pipeline,
        }
    }

    /// Binds `source` as the texture a blit reads.
    pub fn bind(&self, device: &wgpu::Device, source: &wgpu::TextureView) -> BlitBinding {
        BlitBinding {
            bind_group: device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("blit source"),
                layout: &self.source_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(source),
                }],
            }),
        }
    }

    /// Records one blit into `pass`: destination pixel `p` receives source pixel
    /// `p + view.origin`, so the source must cover every pixel of `bounds` (canvas
    /// pixels) that survives the clip against the destination. Same clipping and return
    /// value as [`ContentPipeline::draw`].
    pub fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        view: &ViewBinding,
        source: &BlitBinding,
        bounds: Rect,
    ) -> bool {
        let Some(scissor) = view.view.scissor(bounds) else {
            return false;
        };
        set_scissor(pass, scissor);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &view.bind_group, &[]);
        pass.set_bind_group(1, &source.bind_group, &[]);
        pass.draw(0..3, 0..1);
        true
    }
}
