//! Bind groups of the content and blit pipelines: the destination view and the per-quad data.

use wgpu::util::DeviceExt;

use super::{ContentImage, ContentPipeline, QuadParams, View};
use crate::arena::UniformSlot;

/// Group 0 of both pipelines: the destination's [`View`] in a 16-byte uniform. One per
/// destination texture, owned by the scene. Works with either pipeline.
pub struct ViewBinding {
    pub(super) view: View,
    uniforms: wgpu::Buffer,
    pub(super) bind_group: wgpu::BindGroup,
}

impl ViewBinding {
    /// Creates the uniform and the bind group for a destination described by `view`.
    pub fn new(content: &ContentPipeline, device: &wgpu::Device, view: View) -> Self {
        let uniforms = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("content view"),
            contents: bytemuck::cast_slice(&view.pack()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("content view"),
            layout: &content.view_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        Self {
            view,
            uniforms,
            bind_group,
        }
    }

    /// The destination this binding describes.
    pub fn view(&self) -> View {
        self.view
    }

    /// One small buffer write; does nothing when the view is unchanged.
    pub fn set_view(&mut self, queue: &wgpu::Queue, view: View) {
        if view != self.view {
            self.view = view;
            queue.write_buffer(&self.uniforms, 0, bytemuck::cast_slice(&view.pack()));
        }
    }
}

/// Group 1 of the content pipeline: the quad uniform, the sampler and the image (or the
/// shared 1x1 white texture). A scene item owns one per destination it is drawn into, or
/// shares one when the destinations are equal.
pub struct QuadBinding {
    pub(super) uniforms: UniformSlot,
    pub(super) bind_group: wgpu::BindGroup,
    pub(super) textured: bool,
}

impl QuadBinding {
    /// True when the binding samples an image rather than the white texture.
    pub fn has_image(&self) -> bool {
        self.textured
    }

    /// One small uniform write (in a scene's `prepare`, collected with the rest and uploaded once). The image flag is
    /// the one this binding was built with.
    pub fn write(&self, queue: &wgpu::Queue, params: &QuadParams) {
        self.uniforms
            .write(queue, bytemuck::cast_slice(&params.pack(self.textured)));
    }

    /// Swaps the image: a new bind group, the same uniform buffer. The caller then calls
    /// `write` again, because the image flag may have changed.
    pub fn set_image(
        &mut self,
        content: &ContentPipeline,
        device: &wgpu::Device,
        image: Option<&ContentImage>,
    ) {
        self.textured = image.is_some();
        self.bind_group = content.quad_bind_group(device, &self.uniforms, image);
    }
}
