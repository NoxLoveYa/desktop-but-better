//! Shared fixtures of the content tests: the GPU context, one-quad rendering and pixel helpers.

use dbb_glass::{
    content::{
        quad_bounds, BlitPipeline, ContentImage, ContentPipeline, Fill, QuadParams, View,
        ViewBinding,
    },
    gpu::Gpu,
};

pub struct Ctx {
    pub gpu: Gpu,
    pub content: ContentPipeline,
    pub blit: BlitPipeline,
}

impl Ctx {
    pub fn new() -> Self {
        let gpu = Gpu::new(wgpu::Backends::PRIMARY).expect("these tests need a GPU adapter");
        let content = ContentPipeline::new(&gpu.device, &gpu.queue);
        let blit = BlitPipeline::new(&gpu.device, &content);
        Self { gpu, content, blit }
    }

    pub fn view(&self, origin: [i32; 2], size: [u32; 2]) -> ViewBinding {
        ViewBinding::new(&self.content, &self.gpu.device, View { origin, size })
    }

    /// Clears a `size` target to `clear`, runs `draw` in one render pass and reads it back.
    pub fn render(
        &self,
        size: [u32; 2],
        clear: wgpu::Color,
        draw: impl FnOnce(&mut wgpu::RenderPass<'_>),
    ) -> Vec<u8> {
        let target = self.gpu.target("test target", size[0], size[1]);
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("test pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            draw(&mut pass);
        }
        self.gpu.queue.submit([encoder.finish()]);
        self.gpu.read_rgba8(&target)
    }

    /// Draws one quad (no image unless given) into a transparent `size` target at canvas
    /// origin 0.
    pub fn quad(
        &self,
        size: [u32; 2],
        params: QuadParams,
        image: Option<&ContentImage>,
    ) -> Vec<u8> {
        let view = self.view([0, 0], size);
        let binding = self.content.quad_binding(&self.gpu.device, image);
        binding.write(&self.gpu.queue, &params);
        self.render(size, wgpu::Color::TRANSPARENT, |pass| {
            self.content
                .draw(pass, &view, &binding, quad_bounds(params.rect));
        })
    }

    pub fn no_errors(&self) {
        self.gpu.wait();
        assert_eq!(self.gpu.error_count(), 0, "wgpu reported errors");
    }
}

pub fn px(data: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * width + x) * 4) as usize;
    [data[i], data[i + 1], data[i + 2], data[i + 3]]
}

pub fn solid(rect: [f32; 4], radius: f32, colour: [f32; 4]) -> QuadParams {
    QuadParams {
        rect,
        corner_radius_px: radius,
        fill: Fill::Solid(colour),
        opacity: 1.0,
    }
}

pub fn near(a: u8, b: u8, tol: u8) -> bool {
    a.abs_diff(b) <= tol
}

pub const WHITE: [f32; 4] = [1.0; 4];
