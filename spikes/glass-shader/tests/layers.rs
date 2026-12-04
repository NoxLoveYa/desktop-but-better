//! GPU tests of the scene (tests 11 to 19 of docs/glass-layers.md): a `layers::Scene` with
//! glass, quad and custom items against `GlassRenderer` references and CPU paints, in
//! Composite and Layer mode.
//!
//! They fail when `Gpu::new` finds no adapter, because they must run on the owner's
//! machine. Every test also requires `gpu.error_count() == 0`.

use std::sync::{Arc, Mutex};

use glass_shader::{
    content::{
        premultiply_rgba8, quad_bounds, ContentPipeline, QuadBinding, QuadParams, View, ViewBinding,
    },
    glass::{GlassRenderer, OutputMode},
    gpu::{copy_full, Gpu, Rect},
    layers::{
        Alpha, CustomPaint, Fill, GlassItem, ImageError, ImageId, ItemId, ItemKind, LayerPipelines,
        PaintView, Quad, RectF, Scene, SceneError, SceneOutput,
    },
    params::GlassParams,
};

const W: u32 = 640;
const H: u32 = 360;
const CANVAS: Rect = Rect {
    x: 0,
    y: 0,
    w: W,
    h: H,
};

struct Ctx {
    gpu: Gpu,
    pipelines: LayerPipelines,
    pixels: Vec<u8>,
    backdrop: wgpu::Texture,
}

/// Gradients, a checker, diagonal stripes and discs: refraction and blur change every
/// pixel they touch, and the content is not symmetric.
fn make_backdrop() -> Vec<u8> {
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
    fn new() -> Self {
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

    fn encoder(&self) -> wgpu::CommandEncoder {
        self.gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default())
    }

    fn no_errors(&self) {
        self.gpu.wait();
        assert_eq!(self.gpu.error_count(), 0, "wgpu reported errors");
    }

    fn composite_scene(&self, backdrop: &wgpu::Texture) -> (Scene, wgpu::Texture) {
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

    fn layer_scene(&self, backdrop: &wgpu::Texture, origin: [i32; 2], size: [u32; 2]) -> Scene {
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
    fn draw_composite(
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

    fn draw_layer(&self, scene: &mut Scene, size: [u32; 2]) -> Vec<u8> {
        scene.prepare(&self.gpu).expect("prepare");
        let target = self.gpu.target("test layer", size[0], size[1]);
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = self.encoder();
        scene.encode_layer(&mut enc, &view, None);
        self.gpu.queue.submit([enc.finish()]);
        self.gpu.read_rgba8(&target)
    }

    /// Composite scene of `layout` over the standard backdrop.
    fn composite_layout(&self, layout: &Layout) -> Vec<u8> {
        let (mut scene, target) = self.composite_scene(&self.backdrop);
        layout.populate(self, &mut scene);
        let out = self.draw_composite(&mut scene, &self.backdrop, &target);
        self.no_errors();
        out
    }

    /// Canvas-sized transparent layer scene of `layout`.
    fn layer_layout(&self, layout: &Layout) -> Vec<u8> {
        let mut scene = self.layer_scene(&self.backdrop, [0, 0], [W, H]);
        layout.populate(self, &mut scene);
        let out = self.draw_layer(&mut scene, [W, H]);
        self.no_errors();
        out
    }

    /// Composite scene of `items` (z, glass) over the standard backdrop.
    fn composite_of(&self, items: &[(i32, GlassItem)]) -> Vec<u8> {
        self.composite_layout(&Layout::glass(items))
    }

    /// Canvas-sized transparent layer scene of `items`.
    fn layer_of(&self, items: &[(i32, GlassItem)]) -> Vec<u8> {
        self.layer_layout(&Layout::glass(items))
    }

    /// Adds `rgba` (straight alpha) to the scene.
    fn image(&self, scene: &mut Scene, rgba: &[u8], w: u32, h: u32) -> ImageId {
        scene
            .add_image(&self.gpu, rgba, w, h, Alpha::Straight)
            .expect("add image")
    }

    /// The backdrop with `paint` applied on the CPU, uploaded as a texture.
    fn baked_backdrop(&self, paint: impl FnOnce(&mut [u8])) -> (wgpu::Texture, Vec<u8>) {
        let mut pixels = self.pixels.clone();
        paint(&mut pixels);
        (
            self.gpu.upload_rgba8("baked backdrop", &pixels, W, H),
            pixels,
        )
    }

    /// `GlassRenderer` composites applied one after the other, each over the read-back of
    /// the one before: what a glass over a glass must look like.
    fn stacked_reference(&self, glass: &[GlassItem]) -> Vec<u8> {
        let mut texture = self.backdrop.clone();
        let mut pixels = self.pixels.clone();
        for item in glass {
            pixels = self.single_composite(&texture, item);
            texture = self.gpu.upload_rgba8("stacked reference", &pixels, W, H);
        }
        pixels
    }

    fn single_composite(&self, backdrop: &wgpu::Texture, item: &GlassItem) -> Vec<u8> {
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
    fn single_layer(&self, item: &GlassItem) -> (Vec<u8>, Rect) {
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

fn view_of(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

fn glass(centre: [i32; 2], sigma: f32, half_res: bool) -> GlassItem {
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
fn pair() -> [GlassItem; 2] {
    [glass([260, 180], 2.0, false), glass([380, 200], 2.0, false)]
}

/// A quad as a test describes it: the image is an index into `Layout::images`.
#[derive(Clone)]
struct QuadSpec {
    rect: [f32; 4],
    radius: f32,
    fill: Fill,
    image: Option<usize>,
    opacity: f32,
}

#[derive(Clone)]
enum Spec {
    Glass(GlassItem),
    Quad(QuadSpec),
}

/// A scene as data: straight-alpha images and `(z, item)` pairs, inserted in order.
#[derive(Clone, Default)]
struct Layout {
    images: Vec<(Vec<u8>, u32, u32)>,
    items: Vec<(i32, Spec)>,
}

impl Layout {
    fn glass(items: &[(i32, GlassItem)]) -> Self {
        let mut layout = Self::default();
        for (z, item) in items {
            layout.items.push((*z, Spec::Glass(item.clone())));
        }
        layout
    }

    fn with_glass(mut self, z: i32, item: GlassItem) -> Self {
        self.items.push((z, Spec::Glass(item)));
        self
    }

    fn with_quad(mut self, z: i32, quad: QuadSpec) -> Self {
        self.items.push((z, Spec::Quad(quad)));
        self
    }

    fn with_image(mut self, rgba: Vec<u8>, w: u32, h: u32) -> Self {
        self.images.push((rgba, w, h));
        self
    }

    /// Every item's integer bounds.
    fn bounds(&self) -> Vec<Rect> {
        self.items
            .iter()
            .map(|(_, spec)| match spec {
                Spec::Glass(item) => item.draw_rect(),
                Spec::Quad(q) => quad_bounds(q.rect),
            })
            .collect()
    }

    fn union(&self) -> Rect {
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
    fn populate(&self, ctx: &Ctx, scene: &mut Scene) -> Vec<ItemId> {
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

fn quad_of(q: &QuadSpec, image: Option<ImageId>) -> Quad {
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

const MAGENTA: [f32; 4] = [1.0, 0.0, 1.0, 1.0];
const WHITE: [f32; 4] = [1.0; 4];

/// A sharp-cornered, opaque quad of one colour at an integer rect.
fn flat(rect: [f32; 4], colour: [f32; 4]) -> QuadSpec {
    QuadSpec {
        rect,
        radius: 0.0,
        fill: Fill::Solid(colour),
        image: None,
        opacity: 1.0,
    }
}

/// An untinted image quad.
fn textured(rect: [f32; 4], radius: f32, image: usize) -> QuadSpec {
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
const BAND_QUAD: [f32; 4] = [232.0, 150.0, 40.0, 40.0];

/// An opaque two-colour checker of side 40.
fn checker() -> Vec<u8> {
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
fn icon(seed: u32, size: u32) -> Vec<u8> {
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
fn dock() -> Layout {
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
fn sandwich() -> Layout {
    let [g1, g2] = pair();
    Layout::default()
        .with_glass(0, g1)
        .with_quad(1, flat([300.0, 160.0, 50.0, 40.0], [1.0, 0.8, 0.0, 1.0]))
        .with_glass(2, g2)
}

fn differing(a: &[u8], b: &[u8]) -> usize {
    assert_eq!(a.len(), b.len(), "image sizes differ");
    a.iter().zip(b).filter(|(x, y)| x != y).count()
}

fn max_diff(a: &[u8], b: &[u8]) -> u8 {
    a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap()
}

/// Premultiplied layer over the backdrop on the CPU, the same rounding as the CLI's check
/// (`render::over_on_cpu`, which lives in the binary, not in the library).
fn over_on_cpu(layer: &[u8], backdrop: &[u8], width: u32, rect: Rect) -> Vec<u8> {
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
struct LayerStats {
    opaque: usize,
    partial: usize,
    /// Pixels where rgb > alpha, which a premultiplied layer must not have.
    invalid_premultiplied: usize,
    /// Fully transparent pixels whose rgb is not zero.
    dirty_transparent: usize,
}

fn layer_stats(layer: &[u8]) -> LayerStats {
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
fn crop(data: &[u8], width: u32, rect: Rect) -> Vec<u8> {
    let mut out = Vec::new();
    for y in rect.y..rect.y + rect.h as i32 {
        let start = ((y as u32 * width + rect.x as u32) * 4) as usize;
        out.extend_from_slice(&data[start..start + rect.w as usize * 4]);
    }
    out
}

// ---------------------------------------------------------------------------------------
// Test 11: a one-glass scene is GlassRenderer
// ---------------------------------------------------------------------------------------

#[test]
fn single_glass_scene_equals_glass_renderer_in_both_modes() {
    let ctx = Ctx::new();
    for (sigma, half_res) in [(0.0, false), (2.0, false), (2.0, true)] {
        let item = glass([320, 180], sigma, half_res);

        let reference = ctx.single_composite(&ctx.backdrop, &item);
        let scene = ctx.composite_of(&[(0, item.clone())]);
        assert_eq!(
            differing(&scene, &reference),
            0,
            "composite, sigma {sigma}, half-res {half_res}"
        );

        // Layer: a layer of the draw rect at the draw rect's own position.
        let (reference, rect) = ctx.single_layer(&item);
        let mut layer = ctx.layer_scene(&ctx.backdrop, [rect.x, rect.y], [rect.w, rect.h]);
        layer.insert(0, ItemKind::Glass(item.clone()));
        let out = ctx.draw_layer(&mut layer, [rect.w, rect.h]);
        assert_eq!(
            differing(&out, &reference),
            0,
            "layer, sigma {sigma}, half-res {half_res}"
        );
        // The plan is today's: no dependent glass, and no work texture.
        assert_eq!(layer.stats().dependent_glass, 0);
        assert!(!layer.stats().work_allocated);
        ctx.no_errors();
    }
}

#[test]
fn quarter_resolution_scene_equals_glass_renderer_at_appearance_one() {
    let ctx = Ctx::new();
    let base = glass([320, 180], 2.0, false).params;
    // Appearance 1 resolves to the 1/4 chain (sigma 25 on this 200x100 glass); the pinned item
    // is the sigma 40 of a 400x160 glass, whose blur reach (pad 120) passes the canvas edge.
    let tinted = GlassItem {
        centre: [320, 180],
        params: GlassParams {
            appearance: 1.0,
            blur_scale: 1.0,
            blur_decimation: 0,
            ..base.clone()
        },
    };
    let pinned = GlassItem {
        centre: [320, 180],
        params: base.with_blur(40.0, 4),
    };
    for (name, item) in [("appearance 1", tinted), ("sigma 40, 1/4", pinned)] {
        let r = item.params.resolve();
        assert_eq!(r.decimation, 4, "{name}");
        assert!(r.chain_sigma_px() >= 25.0, "{name}: {}", r.chain_sigma_px());

        let reference = ctx.single_composite(&ctx.backdrop, &item);
        let scene = ctx.composite_of(&[(0, item.clone())]);
        assert_eq!(differing(&scene, &reference), 0, "composite, {name}");

        let (reference, rect) = ctx.single_layer(&item);
        let mut layer = ctx.layer_scene(&ctx.backdrop, [rect.x, rect.y], [rect.w, rect.h]);
        layer.insert(0, ItemKind::Glass(item.clone()));
        let out = ctx.draw_layer(&mut layer, [rect.w, rect.h]);
        assert_eq!(differing(&out, &reference), 0, "layer, {name}");

        // The test can fail: the same glass without its blur is a different image.
        let unblurred = GlassItem {
            centre: item.centre,
            params: GlassParams {
                blur_scale: 0.0,
                ..item.params.clone()
            },
        };
        assert!(differing(&scene, &ctx.composite_of(&[(0, unblurred)])) > 0);
        ctx.no_errors();
    }
}

#[test]
fn glass_at_the_canvas_edge_equals_glass_renderer() {
    let ctx = Ctx::new();
    // Draw rect flush with the top-left and with the bottom-right corner.
    let rect = glass([0, 0], 2.0, false).params.draw_rect([0, 0]);
    let (half_w, half_h) = ((rect.w / 2) as i32, (rect.h / 2) as i32);
    for centre in [[half_w, half_h], [W as i32 - half_w, H as i32 - half_h]] {
        let item = glass(centre, 2.0, false);
        let reference = ctx.single_composite(&ctx.backdrop, &item);
        assert_eq!(differing(&ctx.composite_of(&[(0, item)]), &reference), 0);
    }
}

// ---------------------------------------------------------------------------------------
// Look: the film around the glass, and the glass opacity
// ---------------------------------------------------------------------------------------

#[test]
fn the_dark_line_and_shadow_are_black_film_outside_the_shape() {
    let ctx = Ctx::new();
    let item = glass([320, 180], 2.0, false);
    let margin = item.params.resolve().margin;
    let (layer, rect) = ctx.single_layer(&item);
    // 200x100 glass: shadow radius 9 px + offset 2 px.
    assert_eq!(margin, 11);
    let [mid_x, below] = [rect.w / 2, margin + 100];
    let at = |data: &[u8], x: u32, y: u32| {
        let i = ((y * rect.w + x) * 4) as usize;
        [data[i], data[i + 1], data[i + 2], data[i + 3]]
    };
    // Three px below the bottom edge: dark line tail plus shadow, premultiplied black.
    let film = at(&layer, mid_x, below + 2);
    assert_eq!(film[..3], [0, 0, 0]);
    assert!((1..=40).contains(&film[3]), "film alpha {}", film[3]);
    // The shadow is gone before the draw rect ends.
    assert!(at(&layer, mid_x, rect.h - 1)[3] <= 1);
    let stats = layer_stats(&layer);
    assert_eq!(
        (stats.invalid_premultiplied, stats.dirty_transparent),
        (0, 0)
    );

    // Without the dark line and the shadow nothing is drawn outside the shape, and the draw
    // rect shrinks to the margin_px minimum (4 px).
    let mut plain = item.clone();
    plain.params.edge_dark = 0.0;
    plain.params.shadow_opacity = 0.0;
    let (layer, plain_rect) = ctx.single_layer(&plain);
    assert_eq!((plain_rect.w, plain_rect.h), (208, 108));
    let i = (((4 + 100 + 2) * plain_rect.w + plain_rect.w / 2) * 4) as usize;
    assert_eq!(layer[i..i + 4], [0, 0, 0, 0]);
}

#[test]
fn glass_opacity_scales_the_whole_premultiplied_output() {
    let ctx = Ctx::new();
    let item = glass([320, 180], 2.0, false);
    assert_eq!(item.params.opacity, 1.0);
    let (full, _) = ctx.single_layer(&item);

    let mut half = item.clone();
    half.params.opacity = 0.5;
    let (half_layer, _) = ctx.single_layer(&half);
    // Glass and film alike: every channel, alpha included, is half (within rounding).
    for (f, h) in full.iter().zip(&half_layer) {
        assert!(
            h.abs_diff((f32::from(*f) * 0.5).round() as u8) <= 1,
            "{f} -> {h}"
        );
    }
    assert!(layer_stats(&half_layer).invalid_premultiplied == 0);

    let mut gone = item.clone();
    gone.params.opacity = 0.0;
    let (none, _) = ctx.single_layer(&gone);
    assert!(none.iter().all(|&c| c == 0));
}

#[test]
fn a_rim_power_of_zero_or_less_does_not_turn_the_glass_black() {
    let ctx = Ctx::new();
    let item = glass([320, 180], 2.0, false);
    let (reference, rect) = ctx.single_layer(&item);
    let at = |data: &[u8], x: u32, y: u32| {
        let i = ((y * rect.w + x) * 4) as usize;
        [data[i], data[i + 1], data[i + 2], data[i + 3]]
    };
    let centre = at(&reference, rect.w / 2, rect.h / 2);
    assert!(
        centre[3] == 255 && centre[..3].iter().all(|&c| c > 100),
        "{centre:?}"
    );
    // `pow(0, 0)` was NaN, which `saturate` turned into a black body.
    for power in [0.0, -1.0, f32::NAN] {
        let mut zero = item.clone();
        zero.params.rim_power = power;
        let (layer, _) = ctx.single_layer(&zero);
        let got = at(&layer, rect.w / 2, rect.h / 2);
        assert!(
            got.iter().zip(&centre).all(|(a, b)| a.abs_diff(*b) <= 1),
            "rim_power {power}: centre {got:?} against {centre:?}"
        );
        let stats = layer_stats(&layer);
        assert_eq!(
            (stats.invalid_premultiplied, stats.dirty_transparent),
            (0, 0)
        );
    }
    ctx.no_errors();
}

// ---------------------------------------------------------------------------------------
// Test 14: glass over glass
// ---------------------------------------------------------------------------------------

#[test]
fn glass_over_glass_composite_equals_stacked_renderers() {
    let ctx = Ctx::new();
    let [g1, g2] = pair();
    let reference = ctx.stacked_reference(&[g1.clone(), g2.clone()]);

    let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
    scene.insert(0, ItemKind::Glass(g1.clone()));
    scene.insert(1, ItemKind::Glass(g2.clone()));
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(differing(&out, &reference), 0);
    assert_eq!(scene.stats().dependent_glass, 1);
    assert_eq!(scene.stats().passes, 6);

    // The test can fail: the upper glass drawn from the plain backdrop is a different image.
    let wrong = ctx.single_composite(&ctx.backdrop, &g2);
    let lower = ctx.single_composite(&ctx.backdrop, &g1);
    // The upper glass as it looks on the plain backdrop, laid over the lower glass' image.
    let (layer_pixels, rect) = ctx.single_layer(&g2);
    let mixed = over_on_cpu(&layer_pixels, &lower, W, rect);
    assert!(differing(&mixed, &reference) > 0);
    assert!(differing(&wrong, &reference) > 0);
    ctx.no_errors();
}

#[test]
fn set_z_reverses_the_stack_and_equal_z_keeps_insertion_order() {
    let ctx = Ctx::new();
    let [g1, g2] = pair();
    let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
    let a = scene.insert(0, ItemKind::Glass(g1.clone()));
    scene.insert(1, ItemKind::Glass(g2.clone()));

    // a above b.
    scene.set_z(a, 2);
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    let reference = ctx.stacked_reference(&[g2.clone(), g1.clone()]);
    assert_eq!(differing(&out, &reference), 0, "a above b");

    // Equal z: insertion order, a below b, whichever z.
    scene.set_z(a, 1);
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    let reference = ctx.stacked_reference(&[g1, g2]);
    assert_eq!(differing(&out, &reference), 0, "equal z");
    ctx.no_errors();
}

#[test]
fn hidden_and_removed_items_draw_nothing_and_cause_no_dependency() {
    let ctx = Ctx::new();
    let [g1, g2] = pair();
    let alone = ctx.composite_of(&[(0, g1.clone())]);

    let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
    scene.insert(0, ItemKind::Glass(g1.clone()));
    let upper = scene.insert(1, ItemKind::Glass(g2.clone()));
    scene.set_visible(upper, false);
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(differing(&out, &alone), 0, "hidden");
    assert_eq!(scene.stats().dependent_glass, 0);

    scene.set_visible(upper, true);
    let both = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert!(differing(&both, &alone) > 0);
    assert_eq!(scene.stats().dependent_glass, 1);

    scene.remove(upper);
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(differing(&out, &alone), 0, "removed");
    ctx.no_errors();
}

// ---------------------------------------------------------------------------------------
// Test 17: unblurred dependent glass (snapshot path)
// ---------------------------------------------------------------------------------------

#[test]
fn unblurred_dependent_glass_is_within_one_level_of_the_reference() {
    let ctx = Ctx::new();
    // A blurred glass below an unblurred one.
    let items = [glass([260, 180], 2.0, false), glass([380, 200], 0.0, false)];
    let reference = ctx.stacked_reference(&items);
    let out = ctx.composite_of(&[(0, items[0].clone()), (1, items[1].clone())]);
    let max = max_diff(&out, &reference);
    eprintln!("snapshot path vs reference: max {max}");
    assert!(max <= 1, "max difference {max}");
    // The scene did take the snapshot path, and the reference is not trivially equal.
    assert!(differing(&out, &ctx.composite_of(&[(0, items[0].clone())])) > 0);

    // An unblurred glass below an unblurred one.
    let items = [glass([260, 180], 0.0, false), glass([380, 200], 0.0, false)];
    let reference = ctx.stacked_reference(&items);
    let out = ctx.composite_of(&[(0, items[0].clone()), (1, items[1].clone())]);
    let max = max_diff(&out, &reference);
    eprintln!("snapshot over unblurred vs reference: max {max}");
    assert!(max <= 1, "max difference {max}");
}

// ---------------------------------------------------------------------------------------
// Tests 15 and 16: Layer equals Composite, Layer validity
// ---------------------------------------------------------------------------------------

/// The scenes compared in layer mode: glass pairs and chains with every blur kind, a quad
/// below and above a glass (test 13 and 12), a quad between two glass items, and the dock.
fn layer_scenes() -> Vec<(&'static str, Layout)> {
    let [g1, g2] = pair();
    let lonely = glass([520, 90], 2.0, false);
    let g = glass([320, 180], 2.0, false);
    vec![
        ("pair", Layout::glass(&[(0, g1.clone()), (1, g2.clone())])),
        (
            "chain of three",
            Layout::glass(&[
                (0, glass([260, 180], 2.0, false)),
                (1, glass([380, 200], 0.0, false)),
                (2, glass([330, 150], 3.0, true)),
            ]),
        ),
        (
            "pair and a lonely glass",
            Layout::glass(&[(0, g1), (1, g2), (5, lonely)]),
        ),
        (
            "quad below glass",
            Layout::default()
                .with_glass(0, g.clone())
                .with_quad(-1, flat(BAND_QUAD, MAGENTA)),
        ),
        (
            "quad above glass",
            Layout::default()
                .with_glass(0, g.clone())
                .with_quad(1, flat(BAND_QUAD, MAGENTA)),
        ),
        (
            "image quad below unblurred glass",
            Layout::default()
                .with_image(checker(), 40, 40)
                .with_glass(0, glass([320, 180], 0.0, false))
                .with_quad(-1, textured([232.0, 150.0, 40.0, 40.0], 8.0, 0)),
        ),
        ("quad between two glass", sandwich()),
        ("dock", dock()),
    ]
}

#[test]
fn layer_over_the_backdrop_equals_composite() {
    let ctx = Ctx::new();
    for (name, layout) in layer_scenes() {
        let composite = ctx.composite_layout(&layout);
        let layer = ctx.layer_layout(&layout);
        let over = over_on_cpu(&layer, &ctx.pixels, W, CANVAS);
        assert!(differing(&over, &ctx.pixels) > 0, "{name}: nothing drawn");

        let area = layout.union();
        let (mut sum, mut n, mut max) = (0u64, 0u64, 0u8);
        for y in area.y..area.y + area.h as i32 {
            for x in area.x..area.x + area.w as i32 {
                let i = ((y as u32 * W + x as u32) * 4) as usize;
                for c in 0..3 {
                    let d = over[i + c].abs_diff(composite[i + c]);
                    sum += u64::from(d);
                    n += 1;
                    max = max.max(d);
                }
            }
        }
        let mean = sum as f64 / n as f64;
        eprintln!("{name}: layer vs composite max {max}, mean {mean:.4}");
        assert!(max <= 2, "{name}: max {max}");
        assert!(mean <= 0.3, "{name}: mean {mean}");
    }
}

#[test]
fn layer_is_a_valid_premultiplied_layer() {
    let ctx = Ctx::new();
    for (name, layout) in layer_scenes() {
        let layer = ctx.layer_layout(&layout);
        let stats = layer_stats(&layer);
        assert_eq!(stats.invalid_premultiplied, 0, "{name}: rgb > alpha");
        assert_eq!(stats.dirty_transparent, 0, "{name}: rgb on transparent");
        assert!(stats.opaque + stats.partial > 0, "{name}: nothing drawn");

        // Transparent black outside every item's bounds.
        let bounds = layout.bounds();
        for y in 0..H as i32 {
            for x in 0..W as i32 {
                let inside = bounds.iter().any(|r| {
                    (r.x..r.x + r.w as i32).contains(&x) && (r.y..r.y + r.h as i32).contains(&y)
                });
                if !inside {
                    let i = ((y as u32 * W + x as u32) * 4) as usize;
                    assert_eq!(&layer[i..i + 4], &[0; 4], "{name}: pixel {x},{y}");
                }
            }
        }
    }
}

#[test]
fn offset_and_clipped_layer_equals_the_crop_of_a_canvas_layer() {
    let ctx = Ctx::new();
    let [g1, g2] = pair();
    let items = [(0, g1), (1, g2)];
    let full = ctx.layer_of(&items);

    // A layer window that cuts both draw rects (the second one sticks out on the right),
    // and does not start at the canvas origin: `W` and the layer have different origins.
    let window = Rect {
        x: 150,
        y: 100,
        w: 300,
        h: 200,
    };
    let mut scene = ctx.layer_scene(&ctx.backdrop, [window.x, window.y], [window.w, window.h]);
    for (z, item) in &items {
        scene.insert(*z, ItemKind::Glass(item.clone()));
    }
    let out = ctx.draw_layer(&mut scene, [window.w, window.h]);
    assert_eq!(differing(&out, &crop(&full, W, window)), 0);

    // Moving the window rewrites the uniforms and rebuilds nothing.
    let moved = Rect {
        x: 200,
        y: 60,
        w: 300,
        h: 200,
    };
    scene.set_output(SceneOutput::Layer {
        origin: [moved.x, moved.y],
        size: [moved.w, moved.h],
        clear: wgpu::Color::TRANSPARENT,
    });
    let out = ctx.draw_layer(&mut scene, [moved.w, moved.h]);
    assert_eq!(scene.stats().textures_created, 0);
    assert_eq!(differing(&out, &crop(&full, W, moved)), 0);
    ctx.no_errors();
}

#[test]
fn a_new_backdrop_texture_rebuilds_what_reads_it() {
    let ctx = Ctx::new();
    let [g1, g2] = pair();
    let inverted: Vec<u8> = ctx
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [255 - p[0], 255 - p[1], 255 - p[2], 255])
        .collect();
    let other = ctx.gpu.upload_rgba8("other backdrop", &inverted, W, H);

    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    scene.insert(0, ItemKind::Glass(g1.clone()));
    scene.insert(1, ItemKind::Glass(g2.clone()));
    let before = ctx.draw_layer(&mut scene, [W, H]);

    scene.set_backdrop(&other);
    let after = ctx.draw_layer(&mut scene, [W, H]);
    assert!(differing(&before, &after) > 0);

    let mut fresh = ctx.layer_scene(&other, [0, 0], [W, H]);
    fresh.insert(0, ItemKind::Glass(g1));
    fresh.insert(1, ItemKind::Glass(g2));
    assert_eq!(differing(&after, &ctx.draw_layer(&mut fresh, [W, H])), 0);
    ctx.no_errors();
}

#[test]
fn bgra_backdrop_with_alpha_zero_gives_the_same_layer() {
    let ctx = Ctx::new();
    let swizzled: Vec<u8> = ctx
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[2], p[1], p[0], 0])
        .collect();
    let bgra = ctx
        .gpu
        .backdrop_texture("bgra backdrop", W, H, wgpu::TextureFormat::Bgra8Unorm);
    ctx.gpu.queue.write_texture(
        bgra.as_image_copy(),
        &swizzled,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(W * 4),
            rows_per_image: Some(H),
        },
        wgpu::Extent3d {
            width: W,
            height: H,
            depth_or_array_layers: 1,
        },
    );
    for (name, layout) in layer_scenes() {
        let expected = ctx.layer_layout(&layout);
        let mut scene = ctx.layer_scene(&bgra, [0, 0], [W, H]);
        layout.populate(&ctx, &mut scene);
        let out = ctx.draw_layer(&mut scene, [W, H]);
        assert_eq!(differing(&out, &expected), 0, "{name}");
    }
    ctx.no_errors();
}

// ---------------------------------------------------------------------------------------
// Test 18: events
// ---------------------------------------------------------------------------------------

#[test]
fn nothing_happens_when_nothing_changed() {
    let ctx = Ctx::new();
    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    let id = scene.insert(0, ItemKind::Glass(glass([320, 180], 2.0, false)));

    assert!(scene.prepare(&ctx.gpu).unwrap());
    let first = scene.stats();
    assert!(first.replanned);
    assert_eq!(first.textures_created, 2, "one blur chain");
    assert_eq!(first.buffers_written, 1);
    assert!(!first.work_allocated);

    // Nothing changed: no frame, no work.
    assert!(!scene.prepare(&ctx.gpu).unwrap());
    let idle = scene.stats();
    assert!(!idle.replanned);
    assert_eq!((idle.buffers_written, idle.textures_created), (0, 0));

    // Setters with equal values change nothing.
    let same = glass([320, 180], 2.0, false);
    scene.set_glass(id, &same);
    scene.set_z(id, 0);
    scene.set_visible(id, true);
    assert!(!scene.prepare(&ctx.gpu).unwrap());

    // The backdrop pixels changed: a frame, and nothing else.
    scene.backdrop_changed();
    assert!(scene.prepare(&ctx.gpu).unwrap());
    let stats = scene.stats();
    assert!(!stats.replanned);
    assert_eq!((stats.buffers_written, stats.textures_created), (0, 0));

    // A look value: the uniforms only.
    let mut look = same.clone();
    look.params.fresnel += 0.05;
    look.params.rim_peak += 0.05;
    scene.set_glass(id, &look);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    let stats = scene.stats();
    assert!(!stats.replanned);
    assert_eq!((stats.buffers_written, stats.textures_created), (1, 0));
    assert!(!scene.prepare(&ctx.gpu).unwrap());

    // A move re-plans and reuses nothing it cannot: a new blur chain, no work texture.
    let mut moved = look.clone();
    moved.centre = [300, 170];
    scene.set_glass(id, &moved);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    let stats = scene.stats();
    assert!(stats.replanned);
    assert_eq!(stats.textures_created, 2);
    assert!(!stats.work_allocated);
    ctx.no_errors();
}

#[test]
fn a_dependency_allocates_the_work_texture_once() {
    let ctx = Ctx::new();
    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    let a = scene.insert(0, ItemKind::Glass(glass([260, 180], 2.0, false)));
    let far = glass([520, 90], 2.0, false);
    let near = glass([380, 200], 2.0, false);
    let b = scene.insert(1, ItemKind::Glass(far.clone()));
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert!(!scene.stats().work_allocated, "no dependency yet");
    assert_eq!(scene.stats().dependent_glass, 0);

    // Moving the upper glass over the lower one creates a dependency: W is allocated.
    scene.set_glass(b, &near);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    let stats = scene.stats();
    assert!(stats.work_allocated);
    assert_eq!(stats.dependent_glass, 1);
    assert!(stats.work_region.is_some());

    // Away and back: W is reused (the blur chain of the glass is rebuilt, W is not).
    scene.set_glass(b, &far);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert_eq!(scene.stats().dependent_glass, 0);
    assert_eq!(scene.stats().work_region, None);
    scene.set_glass(b, &near);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert!(!scene.stats().work_allocated, "W is kept");
    assert_eq!(scene.stats().dependent_glass, 1);

    // Reordering and hiding keep W as well.
    scene.set_z(a, 3);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert!(!scene.stats().work_allocated);
    scene.set_visible(b, false);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert_eq!(scene.stats().dependent_glass, 0);
    scene.set_visible(b, true);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert!(!scene.stats().work_allocated);
    assert_eq!(scene.stats().dependent_glass, 1);

    // The picture after all that is the one a fresh scene draws.
    let out = ctx.draw_layer(&mut scene, [W, H]);
    let fresh = ctx.layer_of(&[(3, glass([260, 180], 2.0, false)), (1, near)]);
    assert_eq!(differing(&out, &fresh), 0);
    ctx.no_errors();
}

#[test]
fn the_passes_follow_the_plan() {
    let ctx = Ctx::new();
    let [g1, g2] = pair();

    let (mut scene, _) = ctx.composite_scene(&ctx.backdrop);
    scene.insert(0, ItemKind::Glass(g1.clone()));
    scene.insert(1, ItemKind::Glass(g2.clone()));
    scene.prepare(&ctx.gpu).unwrap();
    assert_eq!(
        scene.passes(),
        [
            "blur H #0",
            "blur V #0",
            "target",
            "blur H #1",
            "blur V #1",
            "target"
        ]
    );

    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    scene.insert(0, ItemKind::Glass(g1));
    scene.insert(1, ItemKind::Glass(g2));
    scene.prepare(&ctx.gpu).unwrap();
    assert_eq!(
        scene.passes(),
        [
            "blur H #0",
            "blur V #0",
            "work",
            "blur H #1",
            "blur V #1",
            "target"
        ]
    );
    assert_eq!(scene.stats().passes as usize, scene.passes().len());
    ctx.no_errors();
}

#[test]
fn switching_the_output_redraws_correctly() {
    let ctx = Ctx::new();
    let [g1, g2] = pair();
    let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
    scene.insert(0, ItemKind::Glass(g1.clone()));
    scene.insert(1, ItemKind::Glass(g2.clone()));
    let composite = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);

    scene.set_output(SceneOutput::Layer {
        origin: [0, 0],
        size: [W, H],
        clear: wgpu::Color::TRANSPARENT,
    });
    let layer = ctx.draw_layer(&mut scene, [W, H]);
    assert_eq!(
        differing(&layer, &ctx.layer_of(&[(0, g1.clone()), (1, g2.clone())])),
        0
    );

    scene.set_output(SceneOutput::Composite {
        target: target.clone(),
    });
    let back = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(differing(&back, &composite), 0);

    // An opaque clear colour: nothing is written as-is, the layer is a src-over of glass
    // on that colour.
    scene.set_output(SceneOutput::Layer {
        origin: [0, 0],
        size: [W, H],
        clear: wgpu::Color {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        },
    });
    let opaque = ctx.draw_layer(&mut scene, [W, H]);
    assert!(opaque.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    ctx.no_errors();
}

// ---------------------------------------------------------------------------------------
// Test 19: errors
// ---------------------------------------------------------------------------------------

#[test]
fn glass_outside_the_canvas_is_an_error_and_not_a_wgpu_failure() {
    let ctx = Ctx::new();
    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    let id = scene.insert(0, ItemKind::Glass(glass([320, 180], 2.0, false)));
    assert!(scene.prepare(&ctx.gpu).unwrap());

    for centre in [
        [50, 180],
        [W as i32 - 50, 180],
        [320, 20],
        [320, H as i32 - 20],
    ] {
        scene.set_glass(id, &glass(centre, 2.0, false));
        assert_eq!(
            scene.prepare(&ctx.gpu),
            Err(SceneError::GlassOutsideCanvas { id }),
            "centre {centre:?}"
        );
        // It stays an error until the cause is fixed.
        assert!(scene.prepare(&ctx.gpu).is_err());
    }

    // Hidden, it does not count; fixed, it draws.
    scene.set_visible(id, false);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    scene.set_visible(id, true);
    assert!(scene.prepare(&ctx.gpu).is_err());
    scene.set_glass(id, &glass([320, 180], 2.0, false));
    assert!(scene.prepare(&ctx.gpu).unwrap());
    let out = ctx.draw_layer(&mut scene, [W, H]);
    assert!(layer_stats(&out).opaque > 0);

    // Empty glass.
    let mut empty = glass([320, 180], 2.0, false);
    empty.params.size_px = [0.0, 0.0];
    empty.params.margin_px = 0;
    scene.set_glass(id, &empty);
    assert_eq!(scene.prepare(&ctx.gpu), Err(SceneError::GlassEmpty { id }));
    ctx.no_errors();
}

#[test]
fn a_composite_target_of_the_wrong_size_is_an_error() {
    let ctx = Ctx::new();
    let small = ctx.gpu.target("small", W / 2, H / 2);
    let mut scene = Scene::new(
        &ctx.gpu,
        &ctx.pipelines,
        &ctx.backdrop,
        SceneOutput::Composite { target: small },
    );
    scene.insert(0, ItemKind::Glass(glass([320, 180], 2.0, false)));
    assert!(matches!(
        scene.prepare(&ctx.gpu),
        Err(SceneError::BadCompositeTarget(_))
    ));
    ctx.no_errors();
}

#[test]
fn an_empty_layer_scene_clears_the_target() {
    let ctx = Ctx::new();
    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [64, 64]);
    let out = ctx.draw_layer(&mut scene, [64, 64]);
    assert!(out.iter().all(|&b| b == 0));
    ctx.no_errors();
}

// ---------------------------------------------------------------------------------------
// Content helpers
// ---------------------------------------------------------------------------------------

fn px(data: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * W + x) * 4) as usize;
    [data[i], data[i + 1], data[i + 2], data[i + 3]]
}

fn inside(r: Rect, x: u32, y: u32) -> bool {
    (r.x..r.x + r.w as i32).contains(&(x as i32)) && (r.y..r.y + r.h as i32).contains(&(y as i32))
}

/// Paints `colour` over `r` clipped to the canvas, opaque, on the CPU.
fn paint_rect(pixels: &mut [u8], r: Rect, colour: [u8; 4]) {
    for y in r.y.max(0)..(r.y + r.h as i32).min(H as i32) {
        for x in r.x.max(0)..(r.x + r.w as i32).min(W as i32) {
            let i = ((y as u32 * W + x as u32) * 4) as usize;
            pixels[i..i + 4].copy_from_slice(&colour);
        }
    }
}

/// Paints the checker texels at the integer position of `r` on the CPU.
fn paint_checker(pixels: &mut [u8], r: Rect) {
    let texels = checker();
    for y in 0..r.h {
        for x in 0..r.w {
            let i = (((r.y as u32 + y) * W + r.x as u32 + x) * 4) as usize;
            let t = ((y * r.w + x) * 4) as usize;
            pixels[i..i + 4].copy_from_slice(&texels[t..t + 4]);
        }
    }
}

const MAGENTA8: [u8; 4] = [255, 0, 255, 255];

/// Every pixel inside `zone` satisfies `want`; every pixel outside equals `reference`.
fn check_zone(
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

// ---------------------------------------------------------------------------------------
// Test 12: content above glass is not refracted
// ---------------------------------------------------------------------------------------

#[test]
fn content_above_glass_is_sharp_and_leaves_the_glass_unchanged() {
    let ctx = Ctx::new();
    let g = glass([320, 180], 2.0, false);
    let zone = quad_bounds(BAND_QUAD);
    let glass_only = [
        ("composite", ctx.composite_of(&[(0, g.clone())])),
        ("layer", ctx.layer_of(&[(0, g.clone())])),
    ];
    let texels = checker();
    for (mode, reference) in &glass_only {
        let composite = *mode == "composite";
        let run = |layout: &Layout| {
            if composite {
                ctx.composite_layout(layout)
            } else {
                ctx.layer_layout(layout)
            }
        };
        let base = || Layout::default().with_glass(0, g.clone());

        // An opaque magenta quad: exactly magenta inside, the glass render around it.
        let out = run(&base().with_quad(1, flat(BAND_QUAD, MAGENTA)));
        check_zone(&format!("{mode} magenta"), &out, reference, zone, |_, _| {
            MAGENTA8
        });
        assert!(differing(&out, reference) > 0, "the quad drew nothing");

        // A checker image quad: the texels, exactly (unscaled, integer-aligned, opaque).
        let out = run(&base()
            .with_image(checker(), 40, 40)
            .with_quad(1, textured(BAND_QUAD, 0.0, 0)));
        check_zone(&format!("{mode} checker"), &out, reference, zone, |x, y| {
            let t = (((y - zone.y as u32) * 40 + (x - zone.x as u32)) * 4) as usize;
            [texels[t], texels[t + 1], texels[t + 2], texels[t + 3]]
        });

        // A rounded quad on a fractional rect: nothing outside its bounds changes, and
        // the middle is solid.
        let rounded = QuadSpec {
            radius: 12.0,
            ..flat([232.5, 150.25, 40.0, 40.0], MAGENTA)
        };
        let bounds = quad_bounds(rounded.rect);
        let out = run(&base().with_quad(1, rounded));
        assert_eq!(px(&out, 252, 170), MAGENTA8, "{mode} rounded centre");
        for y in 0..H {
            for x in 0..W {
                if !inside(bounds, x, y) {
                    assert_eq!(px(&out, x, y), px(reference, x, y), "{mode}: {x},{y}");
                }
            }
        }
    }

    // A translucent texel over the composite: src + dst * (1 - a), within one level.
    let half_red: Vec<u8> = (0..40 * 40).flat_map(|_| [255, 0, 0, 128]).collect();
    let premultiplied = premultiply_rgba8(&half_red);
    let layout = Layout::default()
        .with_glass(0, g)
        .with_image(half_red, 40, 40)
        .with_quad(1, textured(BAND_QUAD, 0.0, 0));
    let out = ctx.composite_layout(&layout);
    let reference = &glass_only[0].1;
    for y in zone.y as u32..zone.y as u32 + zone.h {
        for x in zone.x as u32..zone.x as u32 + zone.w {
            let (o, r) = (px(&out, x, y), px(reference, x, y));
            for c in 0..3 {
                let want =
                    f64::from(premultiplied[c]) + f64::from(r[c]) * f64::from(255 - 128) / 255.0;
                assert!((f64::from(o[c]) - want).abs() <= 1.0, "{x},{y} channel {c}");
            }
        }
    }
    ctx.no_errors();
}

// ---------------------------------------------------------------------------------------
// Test 13: content below glass is refracted
// ---------------------------------------------------------------------------------------

#[test]
fn content_below_glass_is_refracted_like_a_baked_backdrop() {
    let ctx = Ctx::new();
    let g = glass([320, 180], 2.0, false);
    let zone = quad_bounds(BAND_QUAD);
    let glass_only = ctx.composite_of(&[(0, g.clone())]);
    let glass_rect = g.draw_rect();

    type Paint = fn(&mut [u8], Rect);
    let cases: [(&str, Layout, Paint); 2] = [
        (
            "magenta",
            Layout::default()
                .with_glass(0, g.clone())
                .with_quad(-1, flat(BAND_QUAD, MAGENTA)),
            |p, r| paint_rect(p, r, MAGENTA8),
        ),
        (
            "checker",
            Layout::default()
                .with_image(checker(), 40, 40)
                .with_glass(0, g.clone())
                .with_quad(-1, textured(BAND_QUAD, 0.0, 0)),
            paint_checker,
        ),
    ];
    for (name, layout, paint) in cases {
        let (baked, _) = ctx.baked_backdrop(|pixels| paint(pixels, zone));
        let reference = ctx.single_composite(&baked, &g);
        let out = ctx.composite_layout(&layout);
        assert_eq!(differing(&out, &reference), 0, "{name}");

        // The test can fail: the quad is visible through the glass.
        let changed = (0..H)
            .flat_map(|y| (0..W).map(move |x| (x, y)))
            .filter(|&(x, y)| inside(glass_rect, x, y) && px(&out, x, y) != px(&glass_only, x, y))
            .count();
        assert!(changed > 100, "{name}: only {changed} pixels differ");
    }
    ctx.no_errors();
}

#[test]
fn unblurred_glass_over_a_quad_is_within_one_level_of_the_baked_backdrop() {
    let ctx = Ctx::new();
    let g = glass([320, 180], 0.0, false);
    let zone = quad_bounds(BAND_QUAD);
    let (baked, _) = ctx.baked_backdrop(|pixels| paint_rect(pixels, zone, MAGENTA8));
    let reference = ctx.single_composite(&baked, &g);
    let layout = Layout::default()
        .with_glass(0, g.clone())
        .with_quad(-1, flat(BAND_QUAD, MAGENTA));
    let out = ctx.composite_layout(&layout);
    let max = max_diff(&out, &reference);
    eprintln!("quad under unblurred glass vs baked reference: max {max}");
    assert!(max <= 1, "max difference {max}");
    assert!(differing(&out, &ctx.composite_of(&[(0, g)])) > 0);
}

// ---------------------------------------------------------------------------------------
// Quads: order, visibility, opacity 0
// ---------------------------------------------------------------------------------------

#[test]
fn quads_draw_in_z_order_and_excluded_ones_draw_nothing() {
    let ctx = Ctx::new();
    let red = [1.0, 0.0, 0.0, 1.0];
    let green = [0.0, 1.0, 0.0, 1.0];
    let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
    let kind = |rect, colour| ItemKind::Quad(quad_of(&flat(rect, colour), None));
    let a = scene.insert(0, kind([100.0, 100.0, 60.0, 60.0], red));
    let b = scene.insert(0, kind([130.0, 130.0, 60.0, 60.0], green));
    let backdrop = |x, y| px(&ctx.pixels, x, y);

    // Equal z: insertion order, b over a.
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(px(&out, 110, 110), [255, 0, 0, 255]);
    assert_eq!(px(&out, 140, 140), [0, 255, 0, 255]);
    assert_eq!(px(&out, 180, 180), [0, 255, 0, 255]);
    assert_eq!(px(&out, 300, 300), backdrop(300, 300));

    // set_z keeps seq: a above b.
    scene.set_z(a, 5);
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(px(&out, 140, 140), [255, 0, 0, 255]);

    // Hidden: gone, no plan entry.
    scene.set_visible(a, false);
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(px(&out, 110, 110), backdrop(110, 110));
    assert_eq!(px(&out, 140, 140), [0, 255, 0, 255]);
    scene.set_visible(a, true);

    // Opacity 0 is excluded as well; half opacity blends.
    let mut q = quad_of(&flat([100.0, 100.0, 60.0, 60.0], red), None);
    q.opacity = 0.0;
    scene.set_quad(a, &q);
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(px(&out, 110, 110), backdrop(110, 110));
    q.opacity = 0.5;
    scene.set_quad(a, &q);
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    let (o, d) = (px(&out, 110, 110), backdrop(110, 110));
    assert!(o[0].abs_diff(((255 + u32::from(d[0])) / 2) as u8) <= 2);

    scene.remove(b);
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(px(&out, 180, 180), backdrop(180, 180));
    ctx.no_errors();
}

#[test]
fn content_with_no_effect_causes_no_dependency() {
    let ctx = Ctx::new();
    let g = glass([320, 180], 2.0, false);
    let layout = |opacity: f32| {
        let mut quad = flat(BAND_QUAD, MAGENTA);
        quad.opacity = opacity;
        Layout::default()
            .with_glass(0, g.clone())
            .with_quad(-1, quad)
    };
    // Opacity 0 and an empty rect: the plan is the lone glass: blur H, blur V, target.
    for quad in [
        QuadSpec {
            opacity: 0.0,
            ..flat(BAND_QUAD, MAGENTA)
        },
        flat([232.0, 150.0, 0.0, 40.0], MAGENTA),
    ] {
        let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
        Layout::default()
            .with_glass(0, g.clone())
            .with_quad(-1, quad)
            .populate(&ctx, &mut scene);
        assert!(scene.prepare(&ctx.gpu).unwrap());
        assert_eq!(scene.stats().dependent_glass, 0);
        assert!(!scene.stats().work_allocated);
        assert_eq!(scene.passes(), ["blur H #0", "blur V #0", "target"]);
    }
    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    layout(1.0).populate(&ctx, &mut scene);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert_eq!(scene.stats().dependent_glass, 1);
    ctx.no_errors();
}

// ---------------------------------------------------------------------------------------
// The dock scene (test 15 reports its numbers through `layer_over_the_backdrop_equals_composite`)
// ---------------------------------------------------------------------------------------

#[test]
fn dock_scene_plans_one_dependent_glass_and_shares_icon_textures() {
    let ctx = Ctx::new();
    let layout = dock();
    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    layout.populate(&ctx, &mut scene);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    let stats = scene.stats();
    // The button over the last icon depends on the panel and that icon.
    assert_eq!(stats.dependent_glass, 1);
    assert!(stats.work_region.is_some());
    assert_eq!(
        scene.passes(),
        [
            "blur H #0",
            "blur V #0",
            "work",
            "blur H #1",
            "blur V #1",
            "target"
        ]
    );
    // Panel, button: 2 blur chains of 2 textures, plus W; icons and the label need none.
    assert_eq!(stats.textures_created, 5);

    let layer = ctx.draw_layer(&mut scene, [W, H]);
    // Icons are drawn sharp above the panel: an opaque interior pixel is its texel, exactly.
    for (index, seed) in [(0u32, 0u32), (1, 1), (2, 2)] {
        let texels = icon(seed, 56);
        let (tx, ty) = (10u32, 40u32);
        let t = ((ty * 56 + tx) * 4) as usize;
        assert_eq!(texels[t + 3], 255);
        assert_eq!(
            px(&layer, 187 + 70 * index + tx, 140 + ty),
            [texels[t], texels[t + 1], texels[t + 2], 255],
            "icon {index}"
        );
    }
    assert!(layer_stats(&layer).opaque > 0);
    ctx.no_errors();
}

// ---------------------------------------------------------------------------------------
// Images by id
// ---------------------------------------------------------------------------------------

fn solid_image(colour: [u8; 4], w: u32, h: u32) -> Vec<u8> {
    (0..w * h).flat_map(|_| colour).collect()
}

#[test]
fn images_are_shared_replaced_and_removed_by_id() {
    let ctx = Ctx::new();
    let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
    let image = ctx.image(&mut scene, &solid_image([255, 0, 0, 255], 8, 8), 8, 8);
    let quad = |rect, image| Quad {
        image,
        ..quad_of(&textured(rect, 0.0, 0), None)
    };
    let small = scene.insert(
        0,
        ItemKind::Quad(quad([100.0, 100.0, 8.0, 8.0], Some(image))),
    );
    // Scaled up: many quads, one texture.
    let big = scene.insert(
        0,
        ItemKind::Quad(quad([200.0, 100.0, 16.0, 16.0], Some(image))),
    );
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(px(&out, 104, 104), [255, 0, 0, 255]);
    assert_eq!(px(&out, 208, 108), [255, 0, 0, 255]);

    // Re-rasterised at another size: the pixels change, nothing is re-planned, and both
    // quads get one uniform write.
    ctx.gpu.wait();
    scene
        .replace_image(
            &ctx.gpu,
            image,
            &solid_image([0, 0, 255, 255], 4, 4),
            4,
            4,
            Alpha::Straight,
        )
        .unwrap();
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert!(!scene.stats().replanned);
    assert_eq!(scene.stats().buffers_written, 2);
    assert_eq!(scene.stats().textures_created, 0);
    assert_eq!(px(&out, 104, 104), [0, 0, 255, 255]);
    assert_eq!(px(&out, 208, 108), [0, 0, 255, 255]);

    // In use: refused. Unused: freed, once.
    assert_eq!(
        scene.remove_image(image),
        Err(SceneError::ImageInUse { id: image })
    );
    scene.set_quad(small, &quad([100.0, 100.0, 8.0, 8.0], None));
    assert_eq!(
        scene.remove_image(image),
        Err(SceneError::ImageInUse { id: image })
    );
    scene.remove(big);
    assert_eq!(scene.remove_image(image), Ok(()));
    assert_eq!(
        scene.remove_image(image),
        Err(SceneError::UnknownImage { id: image })
    );
    // The quad without an image is the white rect.
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(px(&out, 104, 104), [255, 255, 255, 255]);

    // Bad uploads are errors, not wgpu failures.
    assert_eq!(
        scene.add_image(&ctx.gpu, &[0; 15], 2, 2, Alpha::Straight),
        Err(SceneError::BadImage(ImageError::WrongLength {
            expected: 16,
            got: 15
        }))
    );
    assert_eq!(
        scene.replace_image(&ctx.gpu, image, &[0; 16], 2, 2, Alpha::Straight),
        Err(SceneError::UnknownImage { id: image })
    );
    ctx.no_errors();
}

#[test]
fn a_quad_with_an_unknown_image_is_an_error_when_it_would_draw() {
    let ctx = Ctx::new();
    let mut other = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    let foreign = ctx.image(&mut other, &solid_image([9; 4], 2, 2), 2, 2);

    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    let stray = Quad {
        image: Some(foreign),
        ..quad_of(&textured([10.0, 10.0, 8.0, 8.0], 0.0, 0), None)
    };
    let id = scene.insert(0, ItemKind::Quad(stray.clone()));
    assert_eq!(
        scene.prepare(&ctx.gpu),
        Err(SceneError::UnknownImage { id: foreign })
    );
    // Hidden quads and quads that cannot draw are not checked.
    scene.set_visible(id, false);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    scene.set_visible(id, true);
    assert!(scene.prepare(&ctx.gpu).is_err());
    scene.set_quad(
        id,
        &Quad {
            image: None,
            ..stray
        },
    );
    assert!(scene.prepare(&ctx.gpu).unwrap());
    ctx.no_errors();
}

#[test]
fn a_look_only_change_to_an_unknown_image_is_an_error_not_a_white_quad() {
    let ctx = Ctx::new();
    // The first image of another scene: the same index as `red` below, so only the scene
    // tag tells them apart.
    let mut other = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    let foreign = ctx.image(&mut other, &solid_image([9; 4], 2, 2), 2, 2);

    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    let red = ctx.image(&mut scene, &solid_image([255, 0, 0, 255], 8, 8), 8, 8);
    let blue = ctx.image(&mut scene, &solid_image([0, 0, 255, 255], 8, 8), 8, 8);
    assert_ne!(red, foreign);
    let on = |image| Quad {
        image: Some(image),
        ..quad_of(&textured([10.0, 10.0, 8.0, 8.0], 0.0, 0), None)
    };
    let id = scene.insert(0, ItemKind::Quad(on(red)));
    assert!(scene.prepare(&ctx.gpu).unwrap());

    // Another scene's image, same rect and opacity: a look-only change, which does not
    // re-plan, so it used to bind the white texture and succeed.
    scene.set_quad(id, &on(foreign));
    assert_eq!(
        scene.prepare(&ctx.gpu),
        Err(SceneError::UnknownImage { id: foreign })
    );
    assert!(!scene.stats().replanned);
    // The scene stays dirty until the cause is fixed.
    assert!(scene.prepare(&ctx.gpu).is_err());
    scene.set_quad(id, &on(blue));
    let out = ctx.draw_layer(&mut scene, [W, H]);
    assert_eq!(px(&out, 12, 12), [0, 0, 255, 255], "the fixed quad is blue");

    // An image that was removed: same thing.
    scene.set_quad(id, &on(red));
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert_eq!(scene.remove_image(blue), Ok(()));
    scene.set_quad(id, &on(blue));
    assert_eq!(
        scene.prepare(&ctx.gpu),
        Err(SceneError::UnknownImage { id: blue })
    );
    // A hidden quad is not checked until it is shown.
    scene.set_visible(id, false);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    scene.set_visible(id, true);
    assert_eq!(
        scene.prepare(&ctx.gpu),
        Err(SceneError::UnknownImage { id: blue })
    );
    scene.set_quad(id, &on(red));
    let out = ctx.draw_layer(&mut scene, [W, H]);
    assert_eq!(px(&out, 12, 12), [255, 0, 0, 255]);
    ctx.no_errors();
}

#[test]
fn a_quad_without_width_draws_nothing_and_causes_no_dependency() {
    let ctx = Ctx::new();
    let g = glass([320, 180], 2.0, false);
    let composite = ctx.composite_of(&[(0, g.clone())]);
    let layer = ctx.layer_of(&[(0, g.clone())]);
    // Zero width at a fractional x (it used to cover half of column 232), zero height at a
    // fractional y, and a negative width.
    for rect in [
        [232.5, 150.0, 0.0, 40.0],
        [232.0, 150.5, 40.0, 0.0],
        [232.5, 150.0, -3.0, 40.0],
    ] {
        for z in [-1, 1] {
            let layout = Layout::default()
                .with_glass(0, g.clone())
                .with_quad(z, flat(rect, MAGENTA));
            assert_eq!(
                differing(&ctx.composite_layout(&layout), &composite),
                0,
                "composite {rect:?} z {z}"
            );
            assert_eq!(
                differing(&ctx.layer_layout(&layout), &layer),
                0,
                "layer {rect:?} z {z}"
            );
        }
        // Below the glass it would be a dependency (a work pass, a blur reading `W`); it is
        // not: the plan is the lone glass, blur H, blur V, target.
        let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
        Layout::default()
            .with_glass(0, g.clone())
            .with_quad(-1, flat(rect, MAGENTA))
            .populate(&ctx, &mut scene);
        scene.prepare(&ctx.gpu).unwrap();
        assert_eq!(scene.stats().dependent_glass, 0, "{rect:?}");
        assert_eq!(scene.passes(), ["blur H #0", "blur V #0", "target"]);
    }
    ctx.no_errors();
}

#[test]
fn changing_a_hidden_item_asks_for_no_frame_until_it_is_shown() {
    let ctx = Ctx::new();
    let g = glass([320, 180], 2.0, false);
    let green = [0.0, 1.0, 0.0, 1.0];
    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    let glass_id = scene.insert(0, ItemKind::Glass(g.clone()));
    let quad = quad_of(&flat(BAND_QUAD, MAGENTA), None);
    let quad_id = scene.insert(1, ItemKind::Quad(quad.clone()));
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert!(!scene.prepare(&ctx.gpu).unwrap());

    // A hidden quad: a look change, then a move.
    scene.set_visible(quad_id, false);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    let moved_rect = [
        BAND_QUAD[0] + 10.0,
        BAND_QUAD[1],
        BAND_QUAD[2],
        BAND_QUAD[3],
    ];
    let recoloured = quad_of(&flat(BAND_QUAD, green), None);
    scene.set_quad(quad_id, &recoloured);
    assert!(!scene.prepare(&ctx.gpu).unwrap(), "hidden quad, look");
    scene.set_quad(quad_id, &quad_of(&flat(moved_rect, green), None));
    assert!(!scene.prepare(&ctx.gpu).unwrap(), "hidden quad, move");

    // A hidden glass: a look change, then a move.
    scene.set_visible(glass_id, false);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    let mut look = g.clone();
    look.params.rim_peak += 0.1;
    scene.set_glass(glass_id, &look);
    assert!(!scene.prepare(&ctx.gpu).unwrap(), "hidden glass, look");
    let mut moved = look.clone();
    moved.centre = [330, 185];
    scene.set_glass(glass_id, &moved);
    assert!(!scene.prepare(&ctx.gpu).unwrap(), "hidden glass, move");

    // Shown again, both draw what was set while they were hidden.
    scene.set_visible(glass_id, true);
    scene.set_visible(quad_id, true);
    let out = ctx.draw_layer(&mut scene, [W, H]);
    let fresh = ctx.layer_layout(
        &Layout::default()
            .with_glass(0, moved)
            .with_quad(1, flat(moved_rect, green)),
    );
    assert_eq!(differing(&out, &fresh), 0);
    ctx.no_errors();
}

// ---------------------------------------------------------------------------------------
// Test 18 (quads): events
// ---------------------------------------------------------------------------------------

#[test]
fn quad_changes_cost_what_the_dirty_table_says() {
    let ctx = Ctx::new();
    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    let g = glass([320, 180], 2.0, false);
    let image = ctx.image(&mut scene, &checker(), 40, 40);
    let other = ctx.image(&mut scene, &solid_image([0, 255, 0, 255], 4, 4), 4, 4);
    scene.insert(0, ItemKind::Glass(g.clone()));
    let base = Quad {
        image: Some(image),
        ..quad_of(&textured(BAND_QUAD, 0.0, 0), None)
    };
    let id = scene.insert(1, ItemKind::Quad(base.clone()));

    assert!(scene.prepare(&ctx.gpu).unwrap());
    let first = scene.stats();
    assert!(first.replanned);
    assert_eq!(
        first.textures_created, 2,
        "the blur chain; the quad needs none"
    );
    assert_eq!(first.buffers_written, 2, "glass and quad");
    assert!(!scene.prepare(&ctx.gpu).unwrap());
    let idle = scene.stats();
    assert_eq!((idle.buffers_written, idle.textures_created), (0, 0));

    // Equal values change nothing.
    scene.set_quad(id, &base);
    assert!(!scene.prepare(&ctx.gpu).unwrap());

    // Look-only changes: one uniform write, no re-plan, no texture.
    let looks: Vec<(&str, Quad)> = vec![
        (
            "tint",
            Quad {
                fill: Fill::Solid([1.0, 0.5, 0.5, 1.0]),
                ..base.clone()
            },
        ),
        (
            "radius",
            Quad {
                corner_radius_px: 9.0,
                ..base.clone()
            },
        ),
        (
            "opacity 1 to 0.5",
            Quad {
                opacity: 0.5,
                ..base.clone()
            },
        ),
        (
            "image swap",
            Quad {
                image: Some(other),
                ..base.clone()
            },
        ),
        (
            "image removed",
            Quad {
                image: None,
                ..base.clone()
            },
        ),
        ("back to the start", base.clone()),
    ];
    for (name, quad) in looks {
        scene.set_quad(id, &quad);
        assert!(scene.prepare(&ctx.gpu).unwrap(), "{name}");
        let stats = scene.stats();
        assert!(!stats.replanned, "{name}: replanned");
        assert_eq!(
            (stats.buffers_written, stats.textures_created),
            (1, 0),
            "{name}"
        );
        assert!(!scene.prepare(&ctx.gpu).unwrap(), "{name}: idle");
    }

    // New pixels in the same image: a uniform write and a bind group, no re-plan.
    scene
        .replace_image(&ctx.gpu, image, &checker(), 40, 40, Alpha::Premultiplied)
        .unwrap();
    assert!(scene.prepare(&ctx.gpu).unwrap());
    let stats = scene.stats();
    assert!(!stats.replanned);
    assert_eq!((stats.buffers_written, stats.textures_created), (1, 0));

    // Opacity to 0 re-plans; staying at 0 writes nothing; back above 0 re-plans.
    let hidden = Quad {
        opacity: 0.0,
        ..base.clone()
    };
    scene.set_quad(id, &hidden);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert!(scene.stats().replanned);
    assert_eq!(scene.stats().dependent_glass, 0);
    let out = ctx.draw_layer(&mut scene, [W, H]);
    assert_eq!(differing(&out, &ctx.layer_of(&[(0, g.clone())])), 0);
    // A quad that is not drawn (opacity 0) is not in the draw order: changing its look asks
    // for no frame and writes nothing, like `replace_image` on it.
    scene.set_quad(
        id,
        &Quad {
            fill: Fill::Solid([0.3; 4]),
            ..hidden
        },
    );
    assert!(!scene.prepare(&ctx.gpu).unwrap());
    let stats = scene.stats();
    assert!(!stats.replanned);
    assert_eq!(stats.buffers_written, 0);
    scene.set_quad(id, &base);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert!(scene.stats().replanned);

    // A move re-plans and reuses the blur chain.
    let moved = Quad {
        rect: RectF {
            x: 236.0,
            ..base.rect
        },
        ..base.clone()
    };
    scene.set_quad(id, &moved);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    let stats = scene.stats();
    assert!(stats.replanned);
    assert_eq!((stats.buffers_written, stats.textures_created), (1, 0));

    // A set_z below the glass makes it dependent: W is allocated once, then reused.
    scene.set_quad(id, &base);
    scene.set_z(id, -1);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert!(scene.stats().work_allocated);
    assert_eq!(scene.stats().dependent_glass, 1);
    scene.set_z(id, 1);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert_eq!(scene.stats().dependent_glass, 0);
    scene.set_z(id, -1);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert!(!scene.stats().work_allocated, "W is kept");
    assert_eq!(scene.stats().dependent_glass, 1);

    // The picture after all that is the one a fresh scene draws.
    let out = ctx.draw_layer(&mut scene, [W, H]);
    let fresh = ctx.layer_layout(
        &Layout::default()
            .with_image(checker(), 40, 40)
            .with_glass(0, g)
            .with_quad(-1, textured(BAND_QUAD, 0.0, 0)),
    );
    assert_eq!(differing(&out, &fresh), 0);
    ctx.no_errors();
}

// ---------------------------------------------------------------------------------------
// Test 19 (quads): clipping
// ---------------------------------------------------------------------------------------

#[test]
fn quads_sticking_out_of_the_target_are_clipped_without_wgpu_errors() {
    let ctx = Ctx::new();
    let (w, h) = (W as f32, H as f32);
    let rects = [
        [-20.0, 100.0, 60.0, 60.0],
        [w - 30.0, h - 30.0, 60.0, 60.0],
        [w - 10.0, -10.0, 40.0, 40.0],
        // Entirely outside the canvas.
        [-100.0, -100.0, 50.0, 50.0],
        [w + 10.0, 10.0, 20.0, 20.0],
    ];
    let mut layout = Layout::default();
    for rect in rects {
        layout = layout.with_quad(0, flat(rect, MAGENTA));
    }

    let mut expected = ctx.pixels.clone();
    let mut expected_layer = vec![0u8; expected.len()];
    for rect in rects {
        paint_rect(&mut expected, quad_bounds(rect), MAGENTA8);
        paint_rect(&mut expected_layer, quad_bounds(rect), MAGENTA8);
    }
    assert_eq!(differing(&ctx.composite_layout(&layout), &expected), 0);
    let full = ctx.layer_layout(&layout);
    assert_eq!(differing(&full, &expected_layer), 0);

    // A layer window that cuts the quads too, away from the canvas origin.
    let window = Rect {
        x: 500,
        y: 40,
        w: 140,
        h: 200,
    };
    let mut scene = ctx.layer_scene(&ctx.backdrop, [window.x, window.y], [window.w, window.h]);
    layout.populate(&ctx, &mut scene);
    let out = ctx.draw_layer(&mut scene, [window.w, window.h]);
    assert_eq!(differing(&out, &crop(&full, W, window)), 0);
    ctx.no_errors();
}

#[test]
fn a_quad_outside_the_canvas_below_a_dependent_glass_is_clipped_in_the_work_texture() {
    let ctx = Ctx::new();
    // The glass sits in the top-left corner (its draw rect, margin included, is flush with
    // it); the magenta quad below it sticks out of the canvas, so it is drawn into W
    // (canvas-sized) and into the layer, clipped by both.
    let rect = glass([0, 0], 2.0, false).params.draw_rect([0, 0]);
    let corner = [(rect.w / 2) as i32, (rect.h / 2) as i32];
    let layout = Layout::default()
        .with_glass(0, glass(corner, 2.0, false))
        .with_quad(-1, flat([-30.0, -30.0, 100.0, 100.0], MAGENTA));
    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    layout.populate(&ctx, &mut scene);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert_eq!(scene.stats().dependent_glass, 1);
    assert!(scene.passes().contains(&"work".to_string()));
    let layer = ctx.draw_layer(&mut scene, [W, H]);
    assert_eq!(px(&layer, 5, 5), MAGENTA8);
    let composite = ctx.composite_layout(&layout);
    let over = over_on_cpu(&layer, &ctx.pixels, W, CANVAS);
    assert!(max_diff(&over, &composite) <= 2);
    ctx.no_errors();
}

// ---------------------------------------------------------------------------------------
// The CustomPaint hook
// ---------------------------------------------------------------------------------------

type PaintLog = Arc<Mutex<Vec<Vec<PaintView>>>>;

/// A solid rect painted through the hook with the content pipeline: what a `Quad` does.
struct SolidRect {
    content: ContentPipeline,
    rect: Arc<Mutex<[f32; 4]>>,
    colour: [f32; 4],
    log: PaintLog,
    quad: Option<QuadBinding>,
    views: Vec<(ViewBinding, Rect)>,
}

impl SolidRect {
    fn new(ctx: &Ctx, rect: Arc<Mutex<[f32; 4]>>, colour: [f32; 4], log: PaintLog) -> Self {
        Self {
            content: ContentPipeline::new(&ctx.gpu.device, &ctx.gpu.queue),
            rect,
            colour,
            log,
            quad: None,
            views: Vec::new(),
        }
    }
}

impl CustomPaint for SolidRect {
    fn bounds(&self) -> Rect {
        quad_bounds(*self.rect.lock().unwrap())
    }

    fn prepare(&mut self, gpu: &Gpu, views: &[PaintView]) -> bool {
        self.log.lock().unwrap().push(views.to_vec());
        let quad = self.content.quad_binding(&gpu.device, None);
        quad.write(
            &gpu.queue,
            &QuadParams {
                rect: *self.rect.lock().unwrap(),
                corner_radius_px: 0.0,
                fill: Fill::Solid(self.colour),
                opacity: 1.0,
            },
        );
        self.quad = Some(quad);
        self.views = views
            .iter()
            .map(|v| {
                let view = View {
                    origin: v.origin,
                    size: v.size,
                };
                (
                    ViewBinding::new(&self.content, &gpu.device, view),
                    v.scissor,
                )
            })
            .collect();
        true
    }

    fn paint(&self, pass: &mut wgpu::RenderPass<'_>, view_index: usize) {
        let (view, scissor) = &self.views[view_index];
        if let Some(quad) = &self.quad {
            self.content.draw(pass, view, quad, *scissor);
        }
    }
}

const CUSTOM_RECT: [f32; 4] = [232.5, 150.25, 40.0, 40.0];
const CUSTOM_COLOUR: [f32; 4] = [1.0, 0.5, 0.0, 0.8];

fn equivalent_quad(rect: [f32; 4]) -> QuadSpec {
    flat(rect, CUSTOM_COLOUR)
}

#[test]
fn custom_item_gives_the_pixels_of_the_equivalent_quad() {
    let ctx = Ctx::new();
    let g = glass([320, 180], 2.0, false);
    for z in [1, -1] {
        let layout = Layout::default()
            .with_glass(0, g.clone())
            .with_quad(z, equivalent_quad(CUSTOM_RECT));
        let make = |scene: &mut Scene, log: &PaintLog| {
            scene.insert(0, ItemKind::Glass(g.clone()));
            let rect = Arc::new(Mutex::new(CUSTOM_RECT));
            scene.insert(
                z,
                ItemKind::Custom(Box::new(SolidRect::new(
                    &ctx,
                    rect,
                    CUSTOM_COLOUR,
                    log.clone(),
                ))),
            );
        };

        let log = PaintLog::default();
        let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
        make(&mut scene, &log);
        let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
        assert_eq!(
            differing(&out, &ctx.composite_layout(&layout)),
            0,
            "composite, z {z}"
        );
        assert!(log.lock().unwrap().iter().all(|views| views.len() == 1));

        let log = PaintLog::default();
        let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
        make(&mut scene, &log);
        let out = ctx.draw_layer(&mut scene, [W, H]);
        assert_eq!(
            differing(&out, &ctx.layer_layout(&layout)),
            0,
            "layer, z {z}"
        );

        // Below the dependent glass the item is also painted into W, clipped to D.
        let views = log.lock().unwrap().last().cloned().unwrap();
        let bounds = quad_bounds(CUSTOM_RECT);
        assert_eq!(views[0].scissor, bounds);
        if z < 0 {
            assert_eq!(views.len(), 2, "target and work");
            assert_eq!(views[1].origin, [0, 0]);
            assert_eq!(views[1].size, [W, H]);
            assert_eq!(views[1].scissor, bounds);
        } else {
            assert_eq!(views.len(), 1);
        }
        ctx.no_errors();
    }
}

#[test]
fn custom_items_are_prepared_when_a_frame_is_drawn() {
    let ctx = Ctx::new();
    let g = glass([320, 180], 2.0, false);
    let log = PaintLog::default();
    let rect = Arc::new(Mutex::new(CUSTOM_RECT));
    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    scene.insert(0, ItemKind::Glass(g.clone()));
    let id = scene.insert(
        1,
        ItemKind::Custom(Box::new(SolidRect::new(
            &ctx,
            rect.clone(),
            CUSTOM_COLOUR,
            log.clone(),
        ))),
    );
    let calls = || log.lock().unwrap().len();

    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert_eq!((calls(), scene.stats().custom_updated), (1, 1));
    // Nothing changed: no frame, no call.
    assert!(!scene.prepare(&ctx.gpu).unwrap());
    assert_eq!(calls(), 1);

    // invalidate marks the frame; the bounds are the same, so no re-plan.
    scene.invalidate(id);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert!(!scene.stats().replanned);
    assert_eq!(calls(), 2);

    // A new backdrop frame redraws everything, so the item is prepared again.
    scene.backdrop_changed();
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert_eq!(calls(), 3);

    // New bounds: invalidate re-plans, and the picture is the quad's at the new rect.
    let moved = [300.0, 140.0, 30.0, 50.0];
    *rect.lock().unwrap() = moved;
    scene.invalidate(id);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert!(scene.stats().replanned);
    assert_eq!(calls(), 4);
    let out = ctx.draw_layer(&mut scene, [W, H]);
    let expected = ctx.layer_layout(
        &Layout::default()
            .with_glass(0, g.clone())
            .with_quad(1, equivalent_quad(moved)),
    );
    assert_eq!(differing(&out, &expected), 0);

    // Hidden: not prepared, not drawn.
    scene.set_visible(id, false);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert_eq!(calls(), 4);
    let out = ctx.draw_layer(&mut scene, [W, H]);
    assert_eq!(differing(&out, &ctx.layer_of(&[(0, g)])), 0);
    ctx.no_errors();
}
