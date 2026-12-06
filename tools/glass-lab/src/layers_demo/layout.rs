//! The scene builders of the demo: where every item goes, and the Composite and Layer scenes
//! built from a [`Layout`].

use super::{
    art, centre_of, BADGE_INK, BADGE_SIDE, BADGE_Z, BELOW_GLASS_Z, BELOW_Z, BUTTON_SIZE, ICONS_Z,
    LABEL_Z, PANEL_Z, WINDOW_STAGE_PX,
};
use dbb_glass::{
    geom::{clamp, grow, union},
    Alpha, Fill, GlassItem, GlassParams, Gpu, ImageId, ItemId, ItemKind, LayerPipelines, Quad,
    Rect, RectF, Scene, SceneError, SceneOutput,
};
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
            union,
        );
        Placed {
            window: clamp(grow(all, stage_px), canvas),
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
        self.icons(&mut b, centre, params)?;
        let label = self.label(&mut b, centre)?;
        let badge = self.button(&mut b, centre, params);

        self.extra(&mut b, centre);
        Ok(b.finish(canvas, self.stage_px, panel, label, badge))
    }

    /// A centred row of icons above the panel's centre.
    fn icons(
        &self,
        b: &mut Builder<'_>,
        centre: [i32; 2],
        params: &GlassParams,
    ) -> Result<(), SceneError> {
        let (cx, cy) = (centre[0] as f32, centre[1] as f32);
        let [_, height] = params.size_px;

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
        Ok(())
    }

    /// The label under the icons, when the layout has one. Returns its rect.
    fn label(&self, b: &mut Builder<'_>, centre: [i32; 2]) -> Result<Option<Rect>, SceneError> {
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
        Ok(label)
    }

    /// The glass button over the icons, with its badge. Returns the badge rect.
    fn button(&self, b: &mut Builder<'_>, centre: [i32; 2], params: &GlassParams) -> Option<RectF> {
        let [width, _] = params.size_px;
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
        badge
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
