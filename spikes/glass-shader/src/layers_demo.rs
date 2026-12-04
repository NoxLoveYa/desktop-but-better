//! `--layers`: demo scenes of the z-ordered glass renderer (`docs/glass-layers.md`), built
//! from procedural pixels only. Each scene is rendered in Composite mode (onto the backdrop)
//! and in Layer mode (a transparent window-sized layer, as a DirectComposition swap chain
//! needs), written to `out/layers/*.png`, and checked:
//!
//! * `dock`: a glass panel with five icon quads and a CPU-drawn label above it;
//! * `dock-button`: the same plus a glass button above the icons (glass over content and over
//!   glass) and a red badge above the button;
//! * `quad-below`: a striped quad below a glass item, which must show up refracted.
//!
//! The scene builders ([`Layout`]) are shared with the layer rows of the benchmark.

mod art;
mod checks;

use std::path::Path;

use crate::{
    backdrop::Backdrop,
    gpu::{copy_full, Gpu, Rect},
    imageio::{self, Image},
    layers::{
        Alpha, Fill, GlassItem, ImageId, ItemId, ItemKind, LayerPipelines, PrepareStats, Quad,
        RectF, Scene, SceneError, SceneOutput,
    },
    params::GlassParams,
    plan, render,
};
use checks::{Expect, Report};

pub const PANEL_Z: i32 = 0;
pub const ICONS_Z: i32 = 10;
pub const BUTTON_Z: i32 = 20;
/// The label and the badge sit above every glass item, so they must come out exact.
pub const LABEL_Z: i32 = 25;
pub const BADGE_Z: i32 = 30;
/// A quad under the glass of the `quad-below` scene.
const BELOW_Z: i32 = 0;
const BELOW_GLASS_Z: i32 = 10;

/// Px around the items' bounds that the layer window holds: the preview's bubble window is the
/// glass plus a 48 px stage, and the default draw margin is 18 px of it.
const WINDOW_STAGE_PX: u32 = 30;
const BUTTON_SIZE: [f32; 2] = [112.0, 56.0];
const BADGE_SIDE: f32 = 16.0;
const BADGE_INK: [u8; 3] = [255, 59, 48];
/// Check bands of test 15 of the design doc: the layer over the backdrop against Composite.
const LAYER_MAX_LEVELS: u8 = 2;
const LAYER_MEAN_LEVELS: f64 = 0.3;

/// The backdrop centre: where every demo puts its main glass.
pub fn centre_of(canvas: [u32; 2]) -> [i32; 2] {
    [(canvas[0] / 2) as i32, (canvas[1] / 2) as i32]
}

// ---------------------------------------------------------------------------------------
// Scene builders
// ---------------------------------------------------------------------------------------

/// What a built scene looks like, for the checks and for sizing the layer window.
pub struct Placed {
    /// Canvas rect of the Layer window: every item's bounds grown by the stage, clamped.
    pub window: Rect,
    /// Bounds of every item (glass draw rects, quad pixel bounds), canvas pixels.
    pub bounds: Vec<Rect>,
    /// The main glass item, and its draw rect.
    pub glass: ItemId,
    pub glass_rect: Rect,
    /// The label quad (drawn 1:1), when the scene has one.
    pub label: Option<Rect>,
    /// The badge quad, when the scene has one.
    pub badge: Option<RectF>,
}

/// A panel with content above it: icons, a label, an optional glass button with a badge, and
/// optional extra gradient quads. The z values are fields so the bench can reorder them.
#[derive(Clone, Copy)]
pub struct Dock {
    pub icons: u32,
    pub icons_z: i32,
    pub label_z: Option<i32>,
    /// A glass button over the right end of the icons (112x56, the panel's look).
    pub button_z: Option<i32>,
    /// A red dot on the button's corner (needs the button).
    pub badge: bool,
    /// 24 px gradient quads in a grid of 8 columns, centred on the panel.
    pub extra_quads: u32,
    /// Px between the items' bounds and the Layer window.
    pub stage_px: u32,
}

impl Dock {
    pub const DEMO: Self = Self {
        icons: 5,
        icons_z: ICONS_Z,
        label_z: Some(LABEL_Z),
        button_z: None,
        badge: false,
        extra_quads: 0,
        stage_px: WINDOW_STAGE_PX,
    };
    /// Just the panel, with a window that is exactly its draw rect (what `GlassRenderer`
    /// draws in Layer mode).
    pub const GLASS_ONLY: Self = Self {
        icons: 0,
        label_z: None,
        stage_px: 0,
        ..Self::DEMO
    };
}

#[derive(Clone, Copy)]
pub enum Layout {
    Dock(Dock),
    /// Glass over a striped quad that sticks out on its left.
    QuadBelow,
}

struct Builder<'a> {
    scene: &'a mut Scene,
    gpu: &'a Gpu,
    bounds: Vec<Rect>,
}

impl Builder<'_> {
    fn glass(&mut self, z: i32, item: GlassItem) -> (ItemId, Rect) {
        let rect = item.draw_rect();
        self.bounds.push(rect);
        (self.scene.insert(z, ItemKind::Glass(item)), rect)
    }

    fn image(&mut self, rgba: &[u8], w: u32, h: u32) -> Result<ImageId, SceneError> {
        self.scene.add_image(self.gpu, rgba, w, h, Alpha::Straight)
    }

    fn quad(
        &mut self,
        z: i32,
        rect: RectF,
        corner_radius_px: f32,
        fill: Fill,
        image: Option<ImageId>,
    ) -> ItemId {
        self.bounds.push(rect.pixel_bounds());
        self.scene.insert(
            z,
            ItemKind::Quad(Quad {
                rect,
                corner_radius_px,
                fill,
                image,
                opacity: 1.0,
            }),
        )
    }

    fn finish(
        self,
        canvas: [u32; 2],
        stage_px: u32,
        glass: (ItemId, Rect),
        label: Option<Rect>,
        badge: Option<RectF>,
    ) -> Placed {
        let all = self.bounds.iter().copied().fold(
            Rect {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            },
            plan::union,
        );
        Placed {
            window: plan::clamp(plan::grow(all, stage_px), canvas),
            bounds: self.bounds,
            glass: glass.0,
            glass_rect: glass.1,
            label,
            badge,
        }
    }
}

const WHITE: Fill = Fill::Solid([1.0; 4]);

impl Layout {
    /// Inserts the items (and uploads their images) into `scene`, whose canvas is `canvas`.
    pub fn populate(
        &self,
        scene: &mut Scene,
        gpu: &Gpu,
        canvas: [u32; 2],
        params: &GlassParams,
    ) -> Result<Placed, SceneError> {
        match self {
            Self::Dock(dock) => dock.populate(scene, gpu, canvas, params),
            Self::QuadBelow => quad_below(scene, gpu, canvas, params),
        }
    }
}

impl Dock {
    fn populate(
        &self,
        scene: &mut Scene,
        gpu: &Gpu,
        canvas: [u32; 2],
        params: &GlassParams,
    ) -> Result<Placed, SceneError> {
        let centre = centre_of(canvas);
        let mut b = Builder {
            scene,
            gpu,
            bounds: Vec::new(),
        };
        let panel = b.glass(
            PANEL_Z,
            GlassItem {
                centre,
                params: params.clone(),
            },
        );
        let (cx, cy) = (centre[0] as f32, centre[1] as f32);
        let [width, height] = params.size_px;

        // Icons: a centred row 10 px above the centre; side 0.35 of the height, gap a quarter.
        let side = (0.35 * height).round();
        let gap = (side / 4.0).round();
        let count = self.icons as f32;
        let row_w = count * side + (count - 1.0).max(0.0) * gap;
        for k in 0..self.icons {
            let px = side as u32;
            let image = b.image(&art::icon_rgba(k as usize, px), px, px)?;
            let rect = RectF {
                x: cx - row_w / 2.0 + k as f32 * (side + gap),
                y: cy - 10.0 - side / 2.0,
                w: side,
                h: side,
            };
            b.quad(self.icons_z, rect, side / 4.0, WHITE, Some(image));
        }

        let label = match self.label_z {
            Some(z) => {
                let [w, h] = art::LABEL_SIZE;
                let image = b.image(&art::label_rgba(), w, h)?;
                let rect = Rect {
                    x: centre[0] - (w / 2) as i32,
                    y: centre[1] + 30,
                    w,
                    h,
                };
                let rectf = RectF {
                    x: rect.x as f32,
                    y: rect.y as f32,
                    w: w as f32,
                    h: h as f32,
                };
                b.quad(z, rectf, 0.0, WHITE, Some(image));
                Some(rect)
            }
            None => None,
        };

        let mut badge = None;
        if let Some(z) = self.button_z {
            // 80 px from the panel's right edge, a little below the icon row: it overlaps the
            // last icons and the end of the label.
            let button_centre = [centre[0] + (width / 2.0) as i32 - 80, centre[1] + 6];
            b.glass(
                z,
                GlassItem {
                    centre: button_centre,
                    params: GlassParams {
                        size_px: BUTTON_SIZE,
                        corner_radius_px: BUTTON_SIZE[1] / 2.0,
                        ..params.clone()
                    },
                },
            );
            if self.badge {
                let rect = RectF {
                    x: button_centre[0] as f32 + 38.0 - BADGE_SIDE / 2.0,
                    y: button_centre[1] as f32 - 24.0 - BADGE_SIDE / 2.0,
                    w: BADGE_SIDE,
                    h: BADGE_SIDE,
                };
                let ink = BADGE_INK.map(|c| f32::from(c) / 255.0);
                b.quad(
                    BADGE_Z,
                    rect,
                    BADGE_SIDE / 2.0,
                    Fill::Solid([ink[0], ink[1], ink[2], 1.0]),
                    None,
                );
                badge = Some(rect);
            }
        }

        self.extra(&mut b, centre);
        Ok(b.finish(canvas, self.stage_px, panel, label, badge))
    }

    /// `extra_quads` small gradient rounded squares, 24 px with an 8 px gap, 8 per row.
    fn extra(&self, b: &mut Builder<'_>, centre: [i32; 2]) {
        const SIDE: f32 = 24.0;
        const GAP: f32 = 8.0;
        let n = self.extra_quads;
        if n == 0 {
            return;
        }
        let (cols, rows) = (n.min(8) as f32, n.div_ceil(8) as f32);
        let x0 = centre[0] as f32 - (cols * SIDE + (cols - 1.0) * GAP) / 2.0;
        let y0 = centre[1] as f32 - (rows * SIDE + (rows - 1.0) * GAP) / 2.0;
        for i in 0..n {
            let t = i as f32 / n as f32;
            let rect = RectF {
                x: x0 + (i % 8) as f32 * (SIDE + GAP),
                y: y0 + (i / 8) as f32 * (SIDE + GAP),
                w: SIDE,
                h: SIDE,
            };
            let fill = Fill::Linear {
                from: [0.2 + 0.8 * t, 0.5, 1.0 - 0.8 * t, 1.0],
                to: [1.0 - 0.8 * t, 0.9, 0.3 + 0.5 * t, 1.0],
                start: [0.0, 0.0],
                end: [SIDE, SIDE],
            };
            b.quad(ICONS_Z, rect, 8.0, fill, None);
        }
    }
}

/// A 300x72 striped quad at z 0 sticking out of the glass' left edge (z 10).
fn quad_below(
    scene: &mut Scene,
    gpu: &Gpu,
    canvas: [u32; 2],
    params: &GlassParams,
) -> Result<Placed, SceneError> {
    let centre = centre_of(canvas);
    let mut b = Builder {
        scene,
        gpu,
        bounds: Vec::new(),
    };
    let (w, h) = (300u32, 72u32);
    let image = b.image(&art::stripes_rgba(w, h), w, h)?;
    let rect = RectF {
        x: (centre[0] - 270) as f32,
        y: (centre[1] - 36) as f32,
        w: w as f32,
        h: h as f32,
    };
    b.quad(BELOW_Z, rect, 24.0, WHITE, Some(image));
    let glass = b.glass(
        BELOW_GLASS_Z,
        GlassItem {
            centre,
            params: params.clone(),
        },
    );
    Ok(b.finish(canvas, WINDOW_STAGE_PX, glass, None, None))
}

/// A Composite scene of `layout` over `backdrop`, and the canvas-sized target it draws into
/// (which must hold the backdrop on entry: `copy_full`).
pub fn composite_scene(
    gpu: &Gpu,
    pipelines: &LayerPipelines,
    backdrop: &wgpu::Texture,
    layout: Layout,
    params: &GlassParams,
) -> Result<(Scene, Placed, wgpu::Texture), SceneError> {
    let canvas = [backdrop.width(), backdrop.height()];
    let target = gpu.target("demo composite", canvas[0], canvas[1]);
    let mut scene = Scene::new(
        gpu,
        pipelines,
        backdrop,
        SceneOutput::Composite {
            target: target.clone(),
        },
    );
    let placed = layout.populate(&mut scene, gpu, canvas, params)?;
    Ok((scene, placed, target))
}

/// A Layer scene of `layout` over `backdrop`: a transparent layer as big as the window and at
/// its place on the canvas.
pub fn layer_scene(
    gpu: &Gpu,
    pipelines: &LayerPipelines,
    backdrop: &wgpu::Texture,
    layout: Layout,
    params: &GlassParams,
) -> Result<(Scene, Placed), SceneError> {
    let canvas = [backdrop.width(), backdrop.height()];
    // The window comes from the items, so the real output is set after they are placed.
    let mut scene = Scene::new(
        gpu,
        pipelines,
        backdrop,
        SceneOutput::Layer {
            origin: [0, 0],
            size: [1, 1],
            clear: wgpu::Color::TRANSPARENT,
        },
    );
    let placed = layout.populate(&mut scene, gpu, canvas, params)?;
    scene.set_output(SceneOutput::Layer {
        origin: [placed.window.x, placed.window.y],
        size: [placed.window.w, placed.window.h],
        clear: wgpu::Color::TRANSPARENT,
    });
    Ok((scene, placed))
}

// ---------------------------------------------------------------------------------------
// Rendering and checks
// ---------------------------------------------------------------------------------------

struct Ctx<'a> {
    gpu: &'a Gpu,
    pipelines: LayerPipelines,
    backdrop: &'a wgpu::Texture,
    rgba: &'a [u8],
    canvas: [u32; 2],
    params: &'a GlassParams,
}

struct Rendered {
    /// The whole canvas (Composite) or the window (Layer, premultiplied).
    pixels: Vec<u8>,
    placed: Placed,
    /// What the first `prepare` did.
    stats: PrepareStats,
    /// A second `prepare` after the frame returned `false` (nothing to redraw).
    idle: bool,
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
    fn composite(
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

    fn layer(&self, layout: Layout) -> Result<Rendered, String> {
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

    fn canvas_rect(&self) -> Rect {
        Rect {
            x: 0,
            y: 0,
            w: self.canvas[0],
            h: self.canvas[1],
        }
    }
}

/// Pixels that content above every glass item must show exactly: the opaque pixels of the
/// label image, and the inside of the badge disc (1.5 px away from its edge).
fn exact_pixels(placed: &Placed) -> Vec<Expect> {
    let mut out = Vec::new();
    if let Some(label) = placed.label {
        let image = art::label_rgba();
        for (i, px) in image.as_chunks::<4>().0.iter().enumerate() {
            if px[3] == 255 {
                out.push(Expect {
                    x: label.x + (i as u32 % label.w) as i32,
                    y: label.y + (i as u32 / label.w) as i32,
                    rgba: *px,
                });
            }
        }
    }
    if let Some(badge) = placed.badge {
        let r = badge.w / 2.0;
        let (cx, cy) = (badge.x + r, badge.y + badge.h / 2.0);
        let b = badge.pixel_bounds();
        for y in b.y..b.y + b.h as i32 {
            for x in b.x..b.x + b.w as i32 {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                if (dx * dx + dy * dy).sqrt() <= r - 1.5 {
                    out.push(Expect {
                        x,
                        y,
                        rgba: [BADGE_INK[0], BADGE_INK[1], BADGE_INK[2], 255],
                    });
                }
            }
        }
    }
    out
}

/// The scenes of `--layers` with the plan they must give (passes, dependent glass items).
const SCENES: [(&str, Layout, (u32, u32)); 3] = [
    ("dock", Layout::Dock(Dock::DEMO), (3, 0)),
    (
        "dock-button",
        Layout::Dock(Dock {
            button_z: Some(BUTTON_Z),
            badge: true,
            ..Dock::DEMO
        }),
        (6, 1),
    ),
    ("quad-below", Layout::QuadBelow, (4, 1)),
];

fn work_region(stats: &PrepareStats) -> String {
    stats
        .work_region
        .map_or("none".to_string(), |r| format!("{}x{}", r.w, r.h))
}

/// Renders, checks and saves every demo scene over one backdrop. Returns the number of FAILED
/// check rows.
pub fn run(
    gpu: &Gpu,
    bd: &Backdrop,
    texture: &wgpu::Texture,
    params: &GlassParams,
    out: &Path,
) -> Result<usize, String> {
    let dir = out.join("layers");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    println!("\n# layers demo: backdrop {} ({}x{})", bd.name, bd.w, bd.h);
    let ctx = Ctx {
        gpu,
        pipelines: LayerPipelines::new(&gpu.device, &gpu.queue),
        backdrop: texture,
        rgba: &bd.rgba,
        canvas: [bd.w, bd.h],
        params,
    };
    let mut report = Report::default();
    for (name, layout, expected_plan) in SCENES {
        let tag = format!("{}/{name}", bd.name);
        let composite = ctx.composite(layout, |_, _| {})?;
        let layer = ctx.layer(layout)?;
        check_scene(
            &ctx,
            &mut report,
            &tag,
            layout,
            expected_plan,
            &composite,
            &layer,
        )?;

        // PNGs: the Composite window, and the layer as straight alpha (PNG has no
        // premultiplied form).
        let window = composite.placed.window;
        let crop = Image {
            rgba: composite.pixels,
            w: bd.w,
            h: bd.h,
        }
        .crop(window);
        imageio::save_png(
            &dir.join(format!("{}-{name}-composite.png", bd.name)),
            &crop.rgba,
            crop.w,
            crop.h,
        )?;
        imageio::save_png(
            &dir.join(format!("{}-{name}-layer.png", bd.name)),
            &imageio::unpremultiply(&layer.pixels),
            window.w,
            window.h,
        )?;
    }
    println!(
        "wrote {}",
        std::fs::canonicalize(&dir).unwrap_or(dir).display()
    );
    Ok(report.failed)
}

fn check_scene(
    ctx: &Ctx<'_>,
    report: &mut Report,
    tag: &str,
    layout: Layout,
    expected_plan: (u32, u32),
    composite: &Rendered,
    layer: &Rendered,
) -> Result<(), String> {
    let placed = &composite.placed;
    let window = placed.window;
    let canvas = ctx.canvas_rect();
    println!(
        "\n{tag}: layer window {}x{} at ({}, {}), glass draw rect {}x{}",
        window.w, window.h, window.x, window.y, placed.glass_rect.w, placed.glass_rect.h
    );

    // The plan: pass count and dependent glass, both modes, and nothing to redraw after.
    let facts = |r: &Rendered| (r.stats.passes, r.stats.dependent_glass);
    println!(
        "{tag}: composite passes {} dependent glass {} | layer passes {} dependent glass {} work region {}",
        composite.stats.passes,
        composite.stats.dependent_glass,
        layer.stats.passes,
        layer.stats.dependent_glass,
        work_region(&layer.stats)
    );
    report.row(
        tag,
        "plan",
        facts(composite) == expected_plan && facts(layer) == expected_plan,
        format!(
            "expected {} passes, {} dependent glass",
            expected_plan.0, expected_plan.1
        ),
    );
    report.row(
        tag,
        "idle (second prepare returns false)",
        composite.idle && layer.idle,
        "",
    );

    // Layer over the backdrop equals Composite (the design doc's test 15).
    let cpu = render::over_on_cpu(&layer.pixels, ctx.rgba, ctx.canvas[0], window);
    let d = render::diff_in_rect(&cpu, &composite.pixels, ctx.canvas[0], window);
    report.row(
        tag,
        "layer over backdrop (CPU) vs composite",
        d.max_abs <= LAYER_MAX_LEVELS && d.mean_abs <= LAYER_MEAN_LEVELS,
        format!(
            "mean {:.3}, max {} levels (band: mean <= {LAYER_MEAN_LEVELS}, max <= {LAYER_MAX_LEVELS})",
            d.mean_abs, d.max_abs
        ),
    );

    // Layer validity, and nothing drawn outside the items.
    let stats = render::layer_stats(&layer.pixels);
    report.row(
        tag,
        "layer valid premultiplied",
        stats.invalid_premultiplied == 0 && stats.dirty_transparent == 0,
        format!(
            "rgb>alpha {}, dirty transparent {} (transparent {}, partial {}, opaque {})",
            stats.invalid_premultiplied,
            stats.dirty_transparent,
            stats.transparent,
            stats.partial,
            stats.opaque
        ),
    );
    let layer_outside = checks::layer_filled_outside(&layer.pixels, window, &placed.bounds);
    let composite_outside =
        checks::composite_changed_outside(&composite.pixels, ctx.rgba, canvas, &placed.bounds);
    report.row(
        tag,
        "nothing outside the items' bounds",
        layer_outside == 0 && composite_outside == 0,
        format!(
            "layer pixels filled {layer_outside}, composite pixels changed {composite_outside}"
        ),
    );

    // Content above every glass item is exact, in both modes.
    let expect = exact_pixels(placed);
    if !expect.is_empty() {
        let in_composite = checks::wrong_pixels(&composite.pixels, [0, 0], ctx.canvas[0], &expect);
        let in_layer = checks::wrong_pixels(&layer.pixels, [window.x, window.y], window.w, &expect);
        report.row(
            tag,
            "content above glass is exact",
            in_composite == 0 && in_layer == 0,
            format!(
                "{} pixels (label glyphs, badge disc): composite {in_composite} wrong, layer {in_layer} wrong",
                expect.len()
            ),
        );
    }

    if matches!(layout, Layout::QuadBelow) {
        check_refraction(ctx, report, tag, composite)?;
    }
    Ok(())
}

/// Content below glass is refracted: the scene equals the glass over a backdrop with the quad
/// baked in (`GlassRenderer`, 0 differing bytes), and differs from the glass over the plain
/// backdrop.
fn check_refraction(
    ctx: &Ctx<'_>,
    report: &mut Report,
    tag: &str,
    composite: &Rendered,
) -> Result<(), String> {
    let centre = centre_of(ctx.canvas);
    let hidden = ctx.composite(Layout::QuadBelow, |scene, placed| {
        scene.set_visible(placed.glass, false);
    })?;
    let baked = ctx.gpu.upload_rgba8(
        "baked backdrop",
        &hidden.pixels,
        ctx.canvas[0],
        ctx.canvas[1],
    );
    let (reference, _) = render::composite(ctx.gpu, &baked, centre, ctx.params, None);
    let wrong = checks::differing_bytes(&reference, &composite.pixels);
    report.row(
        tag,
        "content below glass is refracted: scene vs GlassRenderer over the baked backdrop",
        wrong == 0,
        format!("{wrong} differing bytes (want 0)"),
    );

    let (plain, rect) = render::composite(ctx.gpu, ctx.backdrop, centre, ctx.params, None);
    let d = render::diff_in_rect(&plain, &composite.pixels, ctx.canvas[0], rect);
    report.row(
        tag,
        "glass shows the quad: scene vs glass over the plain backdrop",
        d.mean_abs > 1.0,
        format!(
            "mean {:.2}, max {} levels inside the draw rect (want mean > 1)",
            d.mean_abs, d.max_abs
        ),
    );
    Ok(())
}
