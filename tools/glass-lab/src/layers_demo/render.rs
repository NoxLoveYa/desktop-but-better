//! Rendering one demo layout in Composite or Layer mode and reading the pixels back.

use super::layout::{composite_scene, layer_scene, Layout, Placed};
use crate::{
    gpu::{copy_full, Gpu, Rect},
    layers::{LayerPipelines, PrepareStats, Scene, SceneError},
    params::GlassParams,
};
pub(super) struct Ctx<'a> {
    pub(super) gpu: &'a Gpu,
    pub(super) pipelines: LayerPipelines,
    pub(super) backdrop: &'a wgpu::Texture,
    pub(super) rgba: &'a [u8],
    pub(super) canvas: [u32; 2],
    pub(super) params: &'a GlassParams,
}

pub(super) struct Rendered {
    /// The whole canvas (Composite) or the window (Layer, premultiplied).
    pub(super) pixels: Vec<u8>,
    pub(super) placed: Placed,
    /// What the first `prepare` did.
    pub(super) stats: PrepareStats,
    /// A second `prepare` after the frame returned `false` (nothing to redraw).
    pub(super) idle: bool,
}

fn scene_error(e: SceneError) -> String {
    e.to_string()
}

impl Ctx<'_> {
    fn encoder(&self) -> wgpu::CommandEncoder {
        self.gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default())
    }

    /// Renders `layout` in Composite mode; `tweak` runs on the populated scene.
    pub(super) fn composite(
        &self,
        layout: Layout,
        tweak: impl FnOnce(&mut Scene, &Placed),
    ) -> Result<Rendered, String> {
        let (mut scene, placed, target) = composite_scene(
            self.gpu,
            &self.pipelines,
            self.backdrop,
            layout,
            self.params,
        )
        .map_err(scene_error)?;
        tweak(&mut scene, &placed);
        scene.prepare(self.gpu).map_err(scene_error)?;
        let stats = scene.stats();
        let mut enc = self.encoder();
        copy_full(&mut enc, self.backdrop, &target);
        scene.encode_composite(&mut enc, None);
        self.gpu.queue.submit([enc.finish()]);
        let pixels = self.gpu.read_rgba8(&target);
        let idle = !scene.prepare(self.gpu).map_err(scene_error)?;
        Ok(Rendered {
            pixels,
            placed,
            stats,
            idle,
        })
    }

    pub(super) fn layer(&self, layout: Layout) -> Result<Rendered, String> {
        let (mut scene, placed) = layer_scene(
            self.gpu,
            &self.pipelines,
            self.backdrop,
            layout,
            self.params,
        )
        .map_err(scene_error)?;
        scene.prepare(self.gpu).map_err(scene_error)?;
        let stats = scene.stats();
        let target = self
            .gpu
            .target("demo layer", placed.window.w, placed.window.h);
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = self.encoder();
        scene.encode_layer(&mut enc, &view, None);
        self.gpu.queue.submit([enc.finish()]);
        let pixels = self.gpu.read_rgba8(&target);
        let idle = !scene.prepare(self.gpu).map_err(scene_error)?;
        Ok(Rendered {
            pixels,
            placed,
            stats,
            idle,
        })
    }

    pub(super) fn canvas_rect(&self) -> Rect {
        Rect {
            x: 0,
            y: 0,
            w: self.canvas[0],
            h: self.canvas[1],
        }
    }
}
