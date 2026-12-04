//! The layers demo (`docs/glass-layers.md`, "Demo in glass-preview"): the bubble drawn as a
//! glass-shader layer [`Scene`]. The panel is the bubble's own glass (z 0). Four procedural
//! icons and a text label sit on it (z 10, sharp, not refracted), and a glass button
//! (z 20) over the panel's right end refracts the icon below it. Two settings move the
//! items in z (button under the icons, icons under the panel) so each stacking rule can be
//! seen.
//!
//! Every item lies inside the panel's silhouette, so the window size, the capture, the hit
//! test (`hit_test.rs` follows the panel shape) and `Scene::fits` keep working unchanged.
//! The scene draws into the same DirectComposition swap chain through `encode_layer`.

mod icons;
mod text;

use glass_shader::{
    gpu::Gpu,
    layers::{
        Alpha, Fill, GlassItem, ImageId, ItemId, ItemKind, PassLabel, Quad, RectF, Scene,
        SceneError, SceneOutput,
    },
};

use crate::{gfx::Gfx, settings::Settings};

use icons::icon_rgba;

pub const ICON_COUNT: usize = 4;
/// Edge of the uploaded icon images; they are drawn at about 0.35 x the panel height.
const ICON_IMAGE_PX: u32 = 64;
/// The label's text (one line, primary colour).
const LABEL_TEXT: &str = "Layers demo";

const Z_PANEL: i32 = 0;
const Z_CONTENT: i32 = 10;
const Z_ICONS_UNDER_PANEL: i32 = -10;
const Z_BUTTON_ABOVE: i32 = 20;
const Z_BUTTON_UNDER_ICONS: i32 = 5;

/// Glyph colour on the light scheme (L 26 of 255, "near black, L <= 30") and on the dark one
/// (L 240, "near white, L >= 235"); `docs/liquid-glass-look.md`, "Content on glass".
const GLYPH_ON_LIGHT: f32 = 26.0 / 255.0;
const GLYPH_ON_DARK: f32 = 240.0 / 255.0;

/// What the panel shows about the plan: one line of live facts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DemoFacts {
    pub passes: u32,
    pub dependent_glass: u32,
    /// Layer mode: the rect of the work texture that is drawn (`D`), width and height.
    pub work_region: Option<[u32; 2]>,
}

/// Solid grey of the label's glyphs for a scheme value (1 light, 0 dark); the two scheme
/// colours, blended while the scheme cross-fades. Not a blended effect: the glyphs stay a
/// flat colour.
pub fn glyph_level(scheme: f32) -> f32 {
    let s = scheme.clamp(0.0, 1.0);
    GLYPH_ON_DARK + (GLYPH_ON_LIGHT - GLYPH_ON_DARK) * s
}

/// Where everything of the demo sits, in canvas pixels, derived from the panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub icons: [RectF; ICON_COUNT],
    pub icon_radius: f32,
    /// `None` when the label does not fit the panel (a tiny panel).
    pub label: Option<RectF>,
    pub button_centre: [i32; 2],
    pub button_size: [f32; 2],
}

/// All demo lengths scale with this: the panel height, or half its width on a very flat
/// panel, so the row of icons and the button always fit.
fn unit(panel: [f32; 2]) -> f32 {
    panel[1].min(panel[0] * 0.5).max(1.0)
}

/// Em height in pixels of the label's text for a panel size: 16 px at 160 px tall.
pub fn label_font_px(panel: [f32; 2]) -> u32 {
    ((unit(panel) * 0.1).round() as u32).clamp(4, 96)
}

/// The demo's layout for a panel of `panel` px centred at `centre`, with a label image of
/// `label` pixels (`[0, 0]` for none).
///
/// * Icons: side 0.35 u (56 px at u = 160), gap a quarter of a side, one centred row 0.0625 u
///   above the centre, corner radius a quarter of a side.
/// * Label: below the icons, centred, drawn 1:1 (integer position and size).
/// * Button: 0.7 u by 0.35 u, a capsule, in the icons' row with its centre 0.5 u from the
///   panel's right edge, so it lies over the last icon.
pub fn layout(panel: [f32; 2], centre: [i32; 2], label: [u32; 2]) -> Layout {
    let u = unit(panel);
    let side = (0.35 * u).round().max(1.0);
    let gap = (side / 4.0).round();
    let row = 4.0 * side + 3.0 * gap;
    let (cx, cy) = (centre[0] as f32, centre[1] as f32);
    let row_y = cy - (0.0625 * u).round() - (side / 2.0).floor();
    let row_x = cx - (row / 2.0).floor();
    let icons = std::array::from_fn(|i| RectF {
        x: row_x + i as f32 * (side + gap),
        y: row_y,
        w: side,
        h: side,
    });
    let label = (label[0] > 0 && label[0] as f32 <= 0.9 * panel[0]).then(|| {
        let (w, h) = (label[0] as f32, label[1] as f32);
        RectF {
            x: cx - (w / 2.0).floor(),
            y: (cy + 0.29 * u - h / 2.0).round(),
            w,
            h,
        }
    });
    let button_h = side.max(4.0);
    let button_w = (0.7 * u).round().max(button_h);
    Layout {
        icons,
        icon_radius: (side / 4.0).max(0.0),
        label,
        button_centre: [
            (cx + panel[0] / 2.0 - 0.5 * u).round() as i32,
            (cy - (0.0625 * u).round()) as i32,
        ],
        button_size: [button_w, button_h],
    }
}

/// The scene and the ids of its items.
pub struct LayersDemo {
    scene: Scene,
    panel: ItemId,
    icons: [ItemId; ICON_COUNT],
    icon_images: [Option<ImageId>; ICON_COUNT],
    label: ItemId,
    button: ItemId,
    /// The label's text as white coverage; the quad tints it. `None` until it is drawn once
    /// or when GDI could not draw it.
    label_image: Option<ImageId>,
    /// Em height the label image was rasterised at.
    label_px: u32,
    label_size: [u32; 2],
    canvas: [u32; 2],
}

fn blank_quad() -> Quad {
    Quad {
        rect: RectF {
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
        },
        corner_radius_px: 0.0,
        fill: Fill::Solid([1.0; 4]),
        image: None,
        opacity: 1.0,
    }
}

impl LayersDemo {
    /// Builds the scene over `backdrop` (the window-sized capture texture), drawing into a
    /// layer that covers the whole canvas and is cleared to `clear`. `canvas` is the window
    /// size. Items are placed by `sync`.
    pub fn new(
        gfx: &Gfx,
        backdrop: &wgpu::Texture,
        canvas: [u32; 2],
        clear: wgpu::Color,
        settings: &Settings,
    ) -> Self {
        let gpu = &gfx.gpu;
        let mut scene = Scene::new(
            gpu,
            &gfx.layers,
            backdrop,
            SceneOutput::Layer {
                origin: [0, 0],
                size: canvas,
                clear,
            },
        );
        let glass = |params| {
            ItemKind::Glass(GlassItem {
                centre: [(canvas[0] / 2) as i32, (canvas[1] / 2) as i32],
                params,
            })
        };
        let panel = scene.insert(Z_PANEL, glass(settings.effective_glass()));
        // Uploaded once: procedural, so a failed upload (it cannot happen for a valid size)
        // would only leave that icon blank.
        let icon_images: [Option<ImageId>; ICON_COUNT] = std::array::from_fn(|i| {
            scene
                .add_image(
                    gpu,
                    &icon_rgba(i, ICON_IMAGE_PX),
                    ICON_IMAGE_PX,
                    ICON_IMAGE_PX,
                    Alpha::Straight,
                )
                .ok()
        });
        let icons = std::array::from_fn(|_| scene.insert(Z_CONTENT, ItemKind::Quad(blank_quad())));
        let label = scene.insert(Z_CONTENT, ItemKind::Quad(blank_quad()));
        let button = scene.insert(Z_BUTTON_ABOVE, glass(settings.effective_glass()));
        let mut demo = Self {
            scene,
            panel,
            icons,
            icon_images,
            label,
            button,
            label_image: None,
            label_px: 0,
            label_size: [0, 0],
            canvas,
        };
        demo.sync(gpu, settings, clear);
        demo
    }

    fn centre(&self) -> [i32; 2] {
        [(self.canvas[0] / 2) as i32, (self.canvas[1] / 2) as i32]
    }

    /// Re-rasterises the label when its em height changed (a resize), never otherwise.
    fn sync_label_image(&mut self, gpu: &Gpu, panel: [f32; 2]) {
        let px = label_font_px(panel);
        if px == self.label_px {
            return;
        }
        self.label_px = px;
        let Some(text) = text::rasterize(LABEL_TEXT, px) else {
            self.label_size = [0, 0];
            return;
        };
        let [w, h] = text.size;
        let result = match self.label_image {
            Some(id) => self
                .scene
                .replace_image(gpu, id, &text.rgba, w, h, Alpha::Straight)
                .map(|()| id),
            None => self.scene.add_image(gpu, &text.rgba, w, h, Alpha::Straight),
        };
        match result {
            Ok(id) => {
                self.label_image = Some(id);
                self.label_size = [w, h];
            }
            Err(_) => self.label_size = [0, 0],
        }
    }

    /// Puts every item where the settings say. Setters only: the scene ignores equal values,
    /// so an unchanged call costs nothing on the GPU.
    pub fn sync(&mut self, gpu: &Gpu, s: &Settings, clear: wgpu::Color) {
        self.scene.set_output(SceneOutput::Layer {
            origin: [0, 0],
            size: self.canvas,
            clear,
        });
        let params = s.effective_glass();
        let panel = params.size_px;
        let centre = self.centre();
        self.scene.set_glass(
            self.panel,
            &GlassItem {
                centre,
                params: params.clone(),
            },
        );
        self.sync_label_image(gpu, panel);
        let l = layout(panel, centre, self.label_size);

        let icon_z = if s.demo_icons_under_panel {
            Z_ICONS_UNDER_PANEL
        } else {
            Z_CONTENT
        };
        for ((&id, &image), rect) in self.icons.iter().zip(&self.icon_images).zip(l.icons) {
            self.scene.set_z(id, icon_z);
            self.scene.set_quad(
                id,
                &Quad {
                    rect,
                    corner_radius_px: l.icon_radius,
                    image,
                    ..blank_quad()
                },
            );
        }

        let glyph = glyph_level(s.glass.scheme);
        self.scene.set_visible(self.label, l.label.is_some());
        if let Some(rect) = l.label {
            self.scene.set_quad(
                self.label,
                &Quad {
                    rect,
                    image: self.label_image,
                    fill: Fill::Solid([glyph, glyph, glyph, 1.0]),
                    ..blank_quad()
                },
            );
        }

        let mut button = params;
        button.size_px = l.button_size;
        button.corner_radius_px = l.button_size[1] / 2.0;
        self.scene.set_visible(self.button, s.demo_glass_button);
        self.scene.set_z(
            self.button,
            if s.demo_button_under_icons {
                Z_BUTTON_UNDER_ICONS
            } else {
                Z_BUTTON_ABOVE
            },
        );
        self.scene.set_glass(
            self.button,
            &GlassItem {
                centre: l.button_centre,
                params: button,
            },
        );
    }

    /// The pixels of the backdrop texture changed (snapshot, refresh, drag move, live
    /// publish): the next `prepare` asks for a frame.
    pub fn backdrop_changed(&mut self) {
        self.scene.backdrop_changed();
    }

    /// `Ok(true)` when a frame must be drawn, `Ok(false)` when nothing changed since the last
    /// `prepare`.
    pub fn prepare(&mut self, gpu: &Gpu) -> Result<bool, SceneError> {
        self.scene.prepare(gpu)
    }

    /// One label per timed render pass, in encode order. Valid after `prepare`.
    pub fn passes(&self) -> &[PassLabel] {
        self.scene.passes()
    }

    pub fn facts(&self) -> DemoFacts {
        let stats = self.scene.stats();
        DemoFacts {
            passes: stats.passes,
            dependent_glass: stats.dependent_glass,
            work_region: stats.work_region.map(|r| [r.w, r.h]),
        }
    }

    /// Records the frame into the swap chain's view: the scene clears it first.
    pub fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        ts: Option<(&wgpu::QuerySet, u32)>,
    ) {
        self.scene.encode_layer(encoder, target, ts);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape::Shape;

    /// The panel's box for a panel of `panel` px centred at `centre`: (left, top, right, bottom).
    fn panel_box(panel: [f32; 2], centre: [i32; 2]) -> [f32; 4] {
        let (cx, cy) = (centre[0] as f32, centre[1] as f32);
        [
            cx - panel[0] / 2.0,
            cy - panel[1] / 2.0,
            cx + panel[0] / 2.0,
            cy + panel[1] / 2.0,
        ]
    }

    fn inside(outer: [f32; 4], x: f32, y: f32, w: f32, h: f32) -> bool {
        x >= outer[0] - 0.01
            && y >= outer[1] - 0.01
            && x + w <= outer[2] + 0.01
            && y + h <= outer[3] + 0.01
    }

    fn label_for(panel: [f32; 2]) -> [u32; 2] {
        text::rasterize(LABEL_TEXT, label_font_px(panel))
            .expect("GDI can draw text")
            .size
    }

    #[test]
    fn default_layout_has_the_documented_numbers() {
        // 400x160 panel in a 536x296 window.
        let l = layout([400.0, 160.0], [268, 148], [100, 22]);
        // Icons: 56 px, gap 14, row 266 wide, centred, 10 px above the centre.
        assert!(l.icons.iter().all(|r| r.w == 56.0 && r.h == 56.0));
        assert_eq!(l.icons[0].x, 268.0 - 133.0);
        assert_eq!(l.icons[1].x - l.icons[0].x, 70.0);
        assert_eq!(l.icons[0].y, 148.0 - 10.0 - 28.0);
        assert_eq!(l.icon_radius, 14.0);
        // Button: 112x56 capsule, centre 80 px from the right edge, in the icons' row.
        assert_eq!(l.button_size, [112.0, 56.0]);
        assert_eq!(l.button_centre, [268 + 200 - 80, 148 - 10]);
        // It covers the last icon (and stops short of the one before it), which is the point
        // of the glass button.
        let (b_left, b_right) = (
            l.button_centre[0] as f32 - 56.0,
            l.button_centre[0] as f32 + 56.0,
        );
        assert!(b_left <= l.icons[3].x && b_right >= l.icons[3].x + 56.0);
        assert!(b_left > l.icons[2].x + 56.0);
        // Label: below the icons, centred, whole pixels.
        let label = l.label.expect("fits");
        assert!(label.y >= l.icons[0].y + 56.0);
        assert_eq!(label.x, 268.0 - 50.0);
        assert_eq!(label.w, 100.0);
    }

    #[test]
    fn everything_stays_inside_the_panel_for_any_size() {
        let sizes = [
            [40.0, 24.0],
            [41.0, 25.0],
            [100.0, 60.0],
            [400.0, 160.0],
            [401.0, 161.0],
            [800.0, 320.0],
            [1200.0, 800.0],
            [40.0, 800.0],
            [1200.0, 24.0],
            [300.0, 300.0],
        ];
        for panel in sizes {
            let centre = [700, 500];
            let outer = panel_box(panel, centre);
            let l = layout(panel, centre, label_for(panel));
            for (i, r) in l.icons.iter().enumerate() {
                assert!(inside(outer, r.x, r.y, r.w, r.h), "{panel:?} icon {i}");
            }
            // Icons do not overlap each other.
            for pair in l.icons.windows(2) {
                assert!(
                    pair[0].x + pair[0].w <= pair[1].x,
                    "{panel:?} icons overlap"
                );
            }
            let [bw, bh] = l.button_size;
            let (bx, by) = (
                l.button_centre[0] as f32 - bw / 2.0,
                l.button_centre[1] as f32 - bh / 2.0,
            );
            assert!(inside(outer, bx, by, bw, bh), "{panel:?} button");
            assert!(bw >= bh && bh >= 4.0, "{panel:?} button size {bw}x{bh}");
            if let Some(r) = l.label {
                assert!(inside(outer, r.x, r.y, r.w, r.h), "{panel:?} label");
            }
        }
    }

    #[test]
    fn at_a_readable_size_the_label_sits_below_the_icons() {
        for panel in [[200.0, 80.0], [400.0, 160.0], [1200.0, 800.0]] {
            let l = layout(panel, [700, 500], label_for(panel));
            let label = l.label.expect("fits");
            assert!(label.y >= l.icons[0].y + l.icons[0].h, "{panel:?}");
        }
    }

    #[test]
    fn a_label_wider_than_the_panel_is_dropped() {
        assert!(layout([40.0, 24.0], [100, 100], [200, 20]).label.is_none());
        assert!(layout([400.0, 160.0], [200, 100], [0, 0]).label.is_none());
    }

    #[test]
    fn the_demo_lies_inside_the_panel_silhouette() {
        // What the hit test relies on: no demo item reaches outside the panel shape, so clicks on
        // the empty stage still pass through. Checked on the rounded box, corners included.
        let panel = [400.0, 160.0];
        let shape = Shape {
            half_w: 200.0,
            half_h: 80.0,
            radius: 60.0,
        };
        let centre = [268, 148];
        let l = layout(panel, centre, label_for(panel));
        let mut rects: Vec<RectF> = l.icons.to_vec();
        rects.extend(l.label);
        rects.push(RectF {
            x: l.button_centre[0] as f32 - l.button_size[0] / 2.0,
            y: l.button_centre[1] as f32 - l.button_size[1] / 2.0,
            w: l.button_size[0],
            h: l.button_size[1],
        });
        for r in rects {
            for (x, y) in [
                (r.x, r.y),
                (r.x + r.w, r.y),
                (r.x, r.y + r.h),
                (r.x + r.w, r.y + r.h),
            ] {
                let sdf = shape.sdf(x - centre[0] as f32, y - centre[1] as f32);
                assert!(sdf < 0.0, "corner ({x}, {y}) of {r:?} is outside: {sdf}");
            }
        }
    }

    #[test]
    fn glyph_colours_follow_the_scheme_rule() {
        // Light scheme: near black, L <= 30. Dark scheme: near white, L >= 235 (of 255).
        assert!(glyph_level(1.0) * 255.0 <= 30.0);
        assert!(glyph_level(0.0) * 255.0 >= 235.0);
        let mid = glyph_level(0.5);
        assert!(mid > glyph_level(1.0) && mid < glyph_level(0.0));
        assert_eq!(glyph_level(2.0), glyph_level(1.0));
        assert_eq!(glyph_level(-1.0), glyph_level(0.0));
    }

    #[test]
    fn the_label_font_scales_with_the_panel() {
        assert_eq!(label_font_px([400.0, 160.0]), 16);
        assert_eq!(label_font_px([200.0, 80.0]), 8);
        assert_eq!(label_font_px([40.0, 24.0]), 4);
        // A very wide panel is limited by its height, a very flat one by half its width.
        assert_eq!(label_font_px([1200.0, 800.0]), 60);
        assert_eq!(label_font_px([100.0, 800.0]), 5);
    }
}
