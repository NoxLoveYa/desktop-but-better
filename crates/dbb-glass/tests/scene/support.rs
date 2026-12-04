//! Shared fixtures of the scene tests: the GPU context, the backdrop, scene layouts, CPU references and pixel
//! helpers.

use dbb_glass::{
    content::quad_bounds,
    glass::{GlassRenderer, OutputMode},
    gpu::{copy_full, Gpu, Rect},
    layers::{
        Alpha, Fill, GlassItem, ImageId, ItemId, ItemKind, LayerPipelines, Quad, RectF, Scene,
        SceneOutput,
    },
    params::GlassParams,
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

/// A quad as a test describes it: the image is an index into `Layout::images`.
#[derive(Clone)]
pub struct QuadSpec {
    pub rect: [f32; 4],
    pub radius: f32,
    pub fill: Fill,
    pub image: Option<usize>,
    pub opacity: f32,
}

#[derive(Clone)]
pub enum Spec {
    Glass(GlassItem),
    Quad(QuadSpec),
}

/// A scene as data: straight-alpha images and `(z, item)` pairs, inserted in order.
#[derive(Clone, Default)]
pub struct Layout {
    pub images: Vec<(Vec<u8>, u32, u32)>,
    pub items: Vec<(i32, Spec)>,
}

impl Layout {
    pub fn glass(items: &[(i32, GlassItem)]) -> Self {
        let mut layout = Self::default();
        for (z, item) in items {
            layout.items.push((*z, Spec::Glass(item.clone())));
        }
        layout
    }

    pub fn with_glass(mut self, z: i32, item: GlassItem) -> Self {
        self.items.push((z, Spec::Glass(item)));
        self
    }

    pub fn with_quad(mut self, z: i32, quad: QuadSpec) -> Self {
        self.items.push((z, Spec::Quad(quad)));
        self
    }

    pub fn with_image(mut self, rgba: Vec<u8>, w: u32, h: u32) -> Self {
        self.images.push((rgba, w, h));
        self
    }

    /// Every item's integer bounds.
    pub fn bounds(&self) -> Vec<Rect> {
        self.items
            .iter()
            .map(|(_, spec)| match spec {
                Spec::Glass(item) => item.draw_rect(),
                Spec::Quad(q) => quad_bounds(q.rect),
            })
            .collect()
    }

    pub fn union(&self) -> Rect {
        let bounds = self.bounds();
        let x0 = bounds.iter().map(|r| r.x).min().unwrap();
        let y0 = bounds.iter().map(|r| r.y).min().unwrap();
        let x1 = bounds.iter().map(|r| r.x + r.w as i32).max().unwrap();
        let y1 = bounds.iter().map(|r| r.y + r.h as i32).max().unwrap();
        Rect {
            x: x0,
            y: y0,
            w: (x1 - x0) as u32,
            h: (y1 - y0) as u32,
        }
    }

    /// Adds the images, then inserts the items in order. Returns the item ids.
    pub fn populate(&self, ctx: &Ctx, scene: &mut Scene) -> Vec<ItemId> {
        let images: Vec<ImageId> = self
            .images
            .iter()
            .map(|(rgba, w, h)| ctx.image(scene, rgba, *w, *h))
            .collect();
        self.items
            .iter()
            .map(|(z, spec)| {
                let kind = match spec {
                    Spec::Glass(item) => ItemKind::Glass(item.clone()),
                    Spec::Quad(q) => ItemKind::Quad(quad_of(q, q.image.map(|i| images[i]))),
                };
                scene.insert(*z, kind)
            })
            .collect()
    }
}

pub fn quad_of(q: &QuadSpec, image: Option<ImageId>) -> Quad {
    Quad {
        rect: RectF {
            x: q.rect[0],
            y: q.rect[1],
            w: q.rect[2],
            h: q.rect[3],
        },
        corner_radius_px: q.radius,
        fill: q.fill,
        image,
        opacity: q.opacity,
    }
}

pub const MAGENTA: [f32; 4] = [1.0, 0.0, 1.0, 1.0];
pub const WHITE: [f32; 4] = [1.0; 4];

/// A sharp-cornered, opaque quad of one colour at an integer rect.
pub fn flat(rect: [f32; 4], colour: [f32; 4]) -> QuadSpec {
    QuadSpec {
        rect,
        radius: 0.0,
        fill: Fill::Solid(colour),
        image: None,
        opacity: 1.0,
    }
}

/// An untinted image quad.
pub fn textured(rect: [f32; 4], radius: f32, image: usize) -> QuadSpec {
    QuadSpec {
        rect,
        radius,
        fill: Fill::Solid(WHITE),
        image: Some(image),
        opacity: 1.0,
    }
}

/// The quad of tests 12 and 13: inside the glass of `glass([320, 180], ..)`, over its lens
/// band (the glass starts at x 220, the lens bends over 30 px).
pub const BAND_QUAD: [f32; 4] = [232.0, 150.0, 40.0, 40.0];

/// An opaque two-colour checker of side 40.
pub fn checker() -> Vec<u8> {
    (0..40u32 * 40)
        .flat_map(|i| {
            let (x, y) = (i % 40, i / 40);
            if (x / 5 + y / 5) % 2 == 0 {
                [250, 200, 20, 255]
            } else {
                [20, 40, 230, 255]
            }
        })
        .collect()
}

/// A rounded gradient tile with transparent corners and a bright disc, straight alpha: an
/// icon stand-in. `seed` changes the hue.
pub fn icon(seed: u32, size: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let half = size as f32 / 2.0;
    for y in 0..size {
        for x in 0..size {
            let (fx, fy) = (x as f32 + 0.5 - half, y as f32 + 0.5 - half);
            let radius = size as f32 / 4.0;
            let (qx, qy) = (fx.abs() - half + radius, fy.abs() - half + radius);
            let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
            let d = outside + qx.max(qy).min(0.0) - radius;
            let alpha = (0.5 - d).clamp(0.0, 1.0);
            let t = y as f32 / size as f32;
            let mut c = [
                (60 + seed * 50 % 190) as f32 * (1.0 - t) + 230.0 * t,
                (180 - seed * 30 % 120) as f32 * (1.0 - t) + 40.0 * t,
                (40 + seed * 80 % 200) as f32,
            ];
            if fx * fx + fy * fy < (size as f32 / 5.0).powi(2) {
                c = [255.0, 255.0, 255.0];
            }
            out.extend_from_slice(&[c[0] as u8, c[1] as u8, c[2] as u8, (alpha * 255.0) as u8]);
        }
    }
    out
}

/// Panel glass, four icon quads (two share an image), a gradient label pill, all above the
/// panel, and a glass button over the last icon: the dock of the preview demo.
pub fn dock() -> Layout {
    let panel = GlassItem {
        centre: [320, 180],
        params: GlassParams {
            size_px: [300.0, 110.0],
            corner_radius_px: 40.0,
            lens_depth_rel: 30.0 / 110.0,
            ..GlassParams::default()
        }
        .with_blur(2.0, 1),
    };
    let button = GlassItem {
        centre: [420, 168],
        params: GlassParams {
            size_px: [112.0, 56.0],
            corner_radius_px: 28.0,
            lens_depth_rel: 20.0 / 56.0,
            ..GlassParams::default()
        }
        .with_blur(2.0, 1),
    };
    let mut layout = Layout::default()
        .with_image(icon(0, 56), 56, 56)
        .with_image(icon(1, 56), 56, 56)
        .with_image(icon(2, 56), 56, 56)
        .with_glass(0, panel);
    for (i, image) in [0usize, 1, 2, 0].into_iter().enumerate() {
        layout = layout.with_quad(
            10,
            textured([187.0 + 70.0 * i as f32, 140.0, 56.0, 56.0], 14.0, image),
        );
    }
    layout
        .with_quad(
            10,
            QuadSpec {
                rect: [240.0, 205.0, 160.0, 20.0],
                radius: 10.0,
                fill: Fill::Linear {
                    from: [0.95, 0.4, 0.2, 1.0],
                    to: [0.2, 0.5, 0.95, 0.8],
                    start: [0.0, 0.0],
                    end: [160.0, 0.0],
                },
                image: None,
                opacity: 0.9,
            },
        )
        .with_glass(20, button)
}

/// A magenta quad over a glass pair's lower item, with the other glass above it all.
pub fn sandwich() -> Layout {
    let [g1, g2] = pair();
    Layout::default()
        .with_glass(0, g1)
        .with_quad(1, flat([300.0, 160.0, 50.0, 40.0], [1.0, 0.8, 0.0, 1.0]))
        .with_glass(2, g2)
}

pub fn differing(a: &[u8], b: &[u8]) -> usize {
    assert_eq!(a.len(), b.len(), "image sizes differ");
    a.iter().zip(b).filter(|(x, y)| x != y).count()
}

pub fn max_diff(a: &[u8], b: &[u8]) -> u8 {
    a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap()
}

/// Premultiplied layer over the backdrop on the CPU, the same rounding as the CLI's check
/// (`render::over_on_cpu`, which lives in the binary, not in the library).
pub fn over_on_cpu(layer: &[u8], backdrop: &[u8], width: u32, rect: Rect) -> Vec<u8> {
    let mut out = backdrop.to_vec();
    for y in 0..rect.h {
        for x in 0..rect.w {
            let l = ((y * rect.w + x) * 4) as usize;
            let o = (((rect.y as u32 + y) * width + rect.x as u32 + x) * 4) as usize;
            let a = u32::from(layer[l + 3]);
            for c in 0..3 {
                let v = u32::from(layer[l + c]) * 255 + u32::from(out[o + c]) * (255 - a);
                out[o + c] = ((v + 127) / 255).min(255) as u8;
            }
        }
    }
    out
}

#[derive(Default)]
pub struct LayerStats {
    pub opaque: usize,
    pub partial: usize,
    /// Pixels where rgb > alpha, which a premultiplied layer must not have.
    pub invalid_premultiplied: usize,
    /// Fully transparent pixels whose rgb is not zero.
    pub dirty_transparent: usize,
}

pub fn layer_stats(layer: &[u8]) -> LayerStats {
    let mut s = LayerStats::default();
    for px in layer.as_chunks::<4>().0 {
        match px[3] {
            0 => s.dirty_transparent += usize::from(px[..3].iter().any(|&c| c != 0)),
            255 => s.opaque += 1,
            _ => s.partial += 1,
        }
        s.invalid_premultiplied += usize::from(px[..3].iter().any(|&c| c > px[3]));
    }
    s
}

/// Crop of an RGBA image of width `width`.
pub fn crop(data: &[u8], width: u32, rect: Rect) -> Vec<u8> {
    let mut out = Vec::new();
    for y in rect.y..rect.y + rect.h as i32 {
        let start = ((y as u32 * width + rect.x as u32) * 4) as usize;
        out.extend_from_slice(&data[start..start + rect.w as usize * 4]);
    }
    out
}

// ---------------------------------------------------------------------------------------
// Content helpers
// ---------------------------------------------------------------------------------------

pub fn px(data: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * W + x) * 4) as usize;
    [data[i], data[i + 1], data[i + 2], data[i + 3]]
}

pub fn inside(r: Rect, x: u32, y: u32) -> bool {
    (r.x..r.x + r.w as i32).contains(&(x as i32)) && (r.y..r.y + r.h as i32).contains(&(y as i32))
}

/// Paints `colour` over `r` clipped to the canvas, opaque, on the CPU.
pub fn paint_rect(pixels: &mut [u8], r: Rect, colour: [u8; 4]) {
    for y in r.y.max(0)..(r.y + r.h as i32).min(H as i32) {
        for x in r.x.max(0)..(r.x + r.w as i32).min(W as i32) {
            let i = ((y as u32 * W + x as u32) * 4) as usize;
            pixels[i..i + 4].copy_from_slice(&colour);
        }
    }
}

/// Paints the checker texels at the integer position of `r` on the CPU.
pub fn paint_checker(pixels: &mut [u8], r: Rect) {
    let texels = checker();
    for y in 0..r.h {
        for x in 0..r.w {
            let i = (((r.y as u32 + y) * W + r.x as u32 + x) * 4) as usize;
            let t = ((y * r.w + x) * 4) as usize;
            pixels[i..i + 4].copy_from_slice(&texels[t..t + 4]);
        }
    }
}

pub const MAGENTA8: [u8; 4] = [255, 0, 255, 255];

/// Every pixel inside `zone` satisfies `want`; every pixel outside equals `reference`.
pub fn check_zone(
    name: &str,
    out: &[u8],
    reference: &[u8],
    zone: Rect,
    want: impl Fn(u32, u32) -> [u8; 4],
) {
    for y in 0..H {
        for x in 0..W {
            let expected = if inside(zone, x, y) {
                want(x, y)
            } else {
                px(reference, x, y)
            };
            assert_eq!(px(out, x, y), expected, "{name}: pixel {x},{y}");
        }
    }
}

pub fn solid_image(colour: [u8; 4], w: u32, h: u32) -> Vec<u8> {
    (0..w * h).flat_map(|_| colour).collect()
}
