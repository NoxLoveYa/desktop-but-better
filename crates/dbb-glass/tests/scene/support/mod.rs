//! Shared fixtures of the scene tests: the GPU context, the backdrop, scene layouts, CPU references and pixel
//! helpers.

use dbb_glass::{
    gpu::copy_full, Alpha, GlassItem, GlassParams, GlassRenderer, Gpu, ImageId, LayerPipelines,
    OutputMode, Rect, Scene, SceneOutput,
};

mod layout;
mod pixels;

pub use layout::{
    checker, dock, flat, icon, quad_of, sandwich, textured, Layout, QuadSpec, BAND_QUAD, MAGENTA,
};
pub use pixels::{
    check_zone, crop, differing, inside, layer_stats, max_diff, over_on_cpu, paint_checker,
    paint_rect, px, solid_image, MAGENTA8,
};

pub const W: u32 = 640;
pub const H: u32 = 360;
pub const CANVAS: Rect = Rect {
    x: 0,
    y: 0,
    w: W,
    h: H,
};

pub struct Ctx {
    pub gpu: Gpu,
    pub pipelines: LayerPipelines,
    pub pixels: Vec<u8>,
    pub backdrop: wgpu::Texture,
}

/// Gradients, a checker, diagonal stripes and discs: refraction and blur change every
/// pixel they touch, and the content is not symmetric.
pub fn make_backdrop() -> Vec<u8> {
    let mut out = Vec::with_capacity((W * H * 4) as usize);
    for y in 0..H {
        for x in 0..W {
            let mut c = [
                (x * 255 / (W - 1)) as u8,
                (y * 255 / (H - 1)) as u8,
                if (x / 16 + y / 16) % 2 == 0 { 200 } else { 40 },
            ];
            if (x + y) % 48 < 6 {
                c = [255, 255, 255];
            }
            let (dx, dy) = (x as i32 - 300, y as i32 - 170);
            if dx * dx + dy * dy < 50 * 50 {
                c = [255 - c[0], 255 - c[1], 255 - c[2]];
            }
            let (dx, dy) = (x as i32 - 420, y as i32 - 230);
            if dx * dx + dy * dy < 30 * 30 {
                c = [30, 220, 90];
            }
            out.extend_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
    out
}

impl Ctx {
    pub fn new() -> Self {
        let gpu = Gpu::new(wgpu::Backends::PRIMARY).expect("these tests need a GPU adapter");
        let pipelines = LayerPipelines::new(&gpu.device, &gpu.queue);
        let pixels = make_backdrop();
        let backdrop = gpu.upload_rgba8("test backdrop", &pixels, W, H);
        Self {
            gpu,
            pipelines,
            pixels,
            backdrop,
        }
    }

    pub fn encoder(&self) -> wgpu::CommandEncoder {
        self.gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default())
    }

    pub fn no_errors(&self) {
        self.gpu.wait();
        assert_eq!(self.gpu.error_count(), 0, "wgpu reported errors");
    }

    pub fn composite_scene(&self, backdrop: &wgpu::Texture) -> (Scene, wgpu::Texture) {
        let target = self.gpu.target("test composite", W, H);
        let scene = Scene::new(
            &self.gpu,
            &self.pipelines,
            backdrop,
            SceneOutput::Composite {
                target: target.clone(),
            },
        );
        (scene, target)
    }

    pub fn layer_scene(&self, backdrop: &wgpu::Texture, origin: [i32; 2], size: [u32; 2]) -> Scene {
        Scene::new(
            &self.gpu,
            &self.pipelines,
            backdrop,
            SceneOutput::Layer {
                origin,
                size,
                clear: wgpu::Color::TRANSPARENT,
            },
        )
    }

    /// Prepares and draws one frame: the backdrop is copied into `target` first.
    pub fn draw_composite(
        &self,
        scene: &mut Scene,
        backdrop: &wgpu::Texture,
        target: &wgpu::Texture,
    ) -> Vec<u8> {
        scene.prepare(&self.gpu).expect("prepare");
        let mut enc = self.encoder();
        copy_full(&mut enc, backdrop, target);
        scene.encode_composite(&mut enc, None);
        self.gpu.queue.submit([enc.finish()]);
        self.gpu.read_rgba8(target)
    }

    pub fn draw_layer(&self, scene: &mut Scene, size: [u32; 2]) -> Vec<u8> {
        scene.prepare(&self.gpu).expect("prepare");
        let target = self.gpu.target("test layer", size[0], size[1]);
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = self.encoder();
        scene.encode_layer(&mut enc, &view, None);
        self.gpu.queue.submit([enc.finish()]);
        self.gpu.read_rgba8(&target)
    }

    /// Composite scene of `layout` over the standard backdrop.
    pub fn composite_layout(&self, layout: &Layout) -> Vec<u8> {
        let (mut scene, target) = self.composite_scene(&self.backdrop);
        layout.populate(self, &mut scene);
        let out = self.draw_composite(&mut scene, &self.backdrop, &target);
        self.no_errors();
        out
    }

    /// Canvas-sized transparent layer scene of `layout`.
    pub fn layer_layout(&self, layout: &Layout) -> Vec<u8> {
        let mut scene = self.layer_scene(&self.backdrop, [0, 0], [W, H]);
        layout.populate(self, &mut scene);
        let out = self.draw_layer(&mut scene, [W, H]);
        self.no_errors();
        out
    }

    /// Composite scene of `items` (z, glass) over the standard backdrop.
    pub fn composite_of(&self, items: &[(i32, GlassItem)]) -> Vec<u8> {
        self.composite_layout(&Layout::glass(items))
    }

    /// Canvas-sized transparent layer scene of `items`.
    pub fn layer_of(&self, items: &[(i32, GlassItem)]) -> Vec<u8> {
        self.layer_layout(&Layout::glass(items))
    }

    /// Adds `rgba` (straight alpha) to the scene.
    pub fn image(&self, scene: &mut Scene, rgba: &[u8], w: u32, h: u32) -> ImageId {
        scene
            .add_image(&self.gpu, rgba, w, h, Alpha::Straight)
            .expect("add image")
    }

    /// The backdrop with `paint` applied on the CPU, uploaded as a texture.
    pub fn baked_backdrop(&self, paint: impl FnOnce(&mut [u8])) -> (wgpu::Texture, Vec<u8>) {
        let mut pixels = self.pixels.clone();
        paint(&mut pixels);
        (
            self.gpu.upload_rgba8("baked backdrop", &pixels, W, H),
            pixels,
        )
    }

    /// `GlassRenderer` composites applied one after the other, each over the read-back of
    /// the one before: what a glass over a glass must look like.
    pub fn stacked_reference(&self, glass: &[GlassItem]) -> Vec<u8> {
        let mut texture = self.backdrop.clone();
        let mut pixels = self.pixels.clone();
        for item in glass {
            pixels = self.single_composite(&texture, item);
            texture = self.gpu.upload_rgba8("stacked reference", &pixels, W, H);
        }
        pixels
    }

    pub fn single_composite(&self, backdrop: &wgpu::Texture, item: &GlassItem) -> Vec<u8> {
        let renderer = GlassRenderer::new(
            &self.gpu,
            backdrop,
            item.centre,
            &item.params,
            OutputMode::Composite,
            None,
        );
        let out = self.gpu.target("reference composite", W, H);
        let mut enc = self.encoder();
        copy_full(&mut enc, backdrop, &out);
        renderer.encode(&mut enc, &view_of(&out), None);
        self.gpu.queue.submit([enc.finish()]);
        self.gpu.read_rgba8(&out)
    }

    /// `GlassRenderer` in Layer mode: the layer of the draw rect, and the rect.
    pub fn single_layer(&self, item: &GlassItem) -> (Vec<u8>, Rect) {
        let renderer = GlassRenderer::new(
            &self.gpu,
            &self.backdrop,
            item.centre,
            &item.params,
            OutputMode::Layer,
            None,
        );
        let out = self
            .gpu
            .target("reference layer", renderer.rect.w, renderer.rect.h);
        let mut enc = self.encoder();
        renderer.encode(&mut enc, &view_of(&out), None);
        self.gpu.queue.submit([enc.finish()]);
        (self.gpu.read_rgba8(&out), renderer.rect)
    }
}

pub fn view_of(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

pub fn glass(centre: [i32; 2], sigma: f32, half_res: bool) -> GlassItem {
    GlassItem {
        centre,
        params: GlassParams {
            size_px: [200.0, 100.0],
            corner_radius_px: 40.0,
            lens_depth_rel: 0.3,
            ..GlassParams::default()
        }
        // Blur pinned to a sigma and a resolution, whatever Appearance says.
        .with_blur(sigma, if half_res { 2 } else { 1 }),
    }
}

/// Two overlapping glass items: the first below the second.
pub fn pair() -> [GlassItem; 2] {
    [glass([260, 180], 2.0, false), glass([380, 200], 2.0, false)]
}
