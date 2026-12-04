//! The two debug looks of the glass: the backdrop 1:1 inside the glass shape (pass-through) and
//! solid magenta inside it (the purity check), both from `shaders/debug.wgsl`.

use dbb_glass::{
    gpu::{clamp_linear_sampler, fullscreen_pipeline, pass_bind_group_layout},
    GlassParams, Gpu,
};

use super::GlassMode;
use crate::harness::layout::Layout;
pub(super) struct DebugPipeline {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
}

impl DebugPipeline {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("debug"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../../shaders/debug.wgsl").into()),
        });
        let layout = pass_bind_group_layout(device, "debug layout");
        let pipeline = fullscreen_pipeline(device, "debug", &module, &layout, None);
        Self {
            pipeline,
            layout,
            sampler: clamp_linear_sampler(device),
        }
    }

    pub(super) fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        binding: &DebugBinding,
        mode: GlassMode,
        ts: Option<(&wgpu::QuerySet, u32)>,
    ) {
        binding.set_mode(mode);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("debug"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: dbb_glass::gpu::timestamp_writes(ts, 0),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &binding.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

pub(super) struct DebugBinding {
    bind_group: wgpu::BindGroup,
    uniforms: wgpu::Buffer,
    queue: wgpu::Queue,
    window_and_shape: [f32; 8],
    last_mode: std::cell::Cell<Option<GlassMode>>,
}

impl DebugBinding {
    pub(super) fn new(
        gpu: &Gpu,
        pipeline: &DebugPipeline,
        backdrop: &wgpu::Texture,
        layout: &Layout,
        params: &GlassParams,
    ) -> Self {
        let uniforms = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("debug uniforms"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let view = backdrop.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("debug"),
            layout: &pipeline.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&pipeline.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
            ],
        });
        Self {
            bind_group,
            uniforms,
            queue: gpu.queue.clone(),
            window_and_shape: [
                layout.reach as f32,
                layout.reach as f32,
                layout.window.w as f32,
                layout.window.h as f32,
                params.size_px[0] / 2.0,
                params.size_px[1] / 2.0,
                params.corner_radius_px,
                0.0,
            ],
            last_mode: std::cell::Cell::new(None),
        }
    }

    /// One 32-byte uniform write, only when the mode changed.
    fn set_mode(&self, mode: GlassMode) {
        if self.last_mode.get() == Some(mode) {
            return;
        }
        let mut data = self.window_and_shape;
        data[7] = if mode == GlassMode::Magenta { 1.0 } else { 0.0 };
        let mut bytes = [0u8; 32];
        for (chunk, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(data) {
            chunk.copy_from_slice(&value.to_le_bytes());
        }
        self.queue.write_buffer(&self.uniforms, 0, &bytes);
        self.last_mode.set(Some(mode));
    }
}
