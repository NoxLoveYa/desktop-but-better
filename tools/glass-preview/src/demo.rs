//! The layers demo (`docs/glass-layers.md`, "Demo in glass-preview"): the bubble drawn as a
//! glass-shader layer [`Scene`]. The panel is the bubble's own glass (z 0). Four procedural
//! icons and a text label sit on it (z 10, sharp, not refracted), and a glass button
//! (z 20) over the panel's right end refracts the icon below it. Two settings move the
//! items in z (button under the icons, icons under the panel) so each stacking rule can be
//! seen.
//!
//! Every item lies inside the panel's silhouette, so the window size, the capture, the hit
//! test (`dbb_win::hit_test` follows the panel shape) and `Scene::fits` keep working
//! unchanged. The scene draws into the same DirectComposition swap chain through `encode_layer`.

mod icons;

use dbb_glass::{
    scene::PassLabel, scheme::glyph_level, Alpha, Fill, GlassItem, Gpu, ImageId, ItemId, ItemKind,
    Quad, RectF, Scene, SceneError, SceneOutput,
};
use dbb_win::text::{self, Face, TextError};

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

/// What the panel shows about the plan: one line of live facts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DemoFacts {
    pub passes: u32,
    pub dependent_glass: u32,
    /// Layer mode: the rect of the work texture that is drawn (`D`), width and height.
    pub work_region: Option<[u32; 2]>,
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
        let text = match text::rasterize(LABEL_TEXT, px) {
            Ok(text) => text,
            Err(e) => {
                if e == TextError::NoFont {
                    errln!("demo label: no font could be created, the demo has no label");
                }
                self.label_size = [0, 0];
                return;
            }
        };
        if text.face == Face::SystemDefault {
            outln!(
                "demo label: Segoe UI is not available, drawing it in the system's default face"
            );
        }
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
mod tests;
