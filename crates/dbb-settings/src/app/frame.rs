//! One frame of the window (`docs/settings-glass.md` 6): run the UI, bring the glass layer to the plates it reported, tessellate
//! and paint.
//!
//! The kinds of frame, by what costs what:
//!
//! | Trigger | egui run + tessellate | Glass layer | Present |
//! |---|---|---|---|
//! | Input, a settings change, egui's own repaint deadline | yes | redrawn only when the plates, the look or the size changed | the layer and fresh egui |
//! | Nothing | none | none | none |
//!
//! There is no frame without a trigger: [`Running::render`] runs only for a redraw request, and a redraw is requested only
//! by an event that changed something. (Refraction, P5, adds the backdrop frame: the last primitives replayed under a
//! fresh layer, no UI run.)

use std::time::{Duration, Instant};

use egui::epaint::ClippedShape;

use crate::gfx::Painted;
use crate::page::Page;
use crate::ui::{self, skin, theme, View};
use dbb_config::GlassMode;

use super::Running;
use crate::preview::{self, Preview};

impl Running {
    /// The palette of the window in the scheme it has now: the glass palette of a glass window, else the classic one.
    pub(super) fn palette(&self) -> theme::Palette {
        match &self.glass {
            Some(glass) => glass.palette(self.applied.0),
            None => theme::palette(self.applied.0),
        }
    }

    /// The preview strip as a texture, drawn again only when the look, the size or the backdrop changed. `None` off the
    /// Appearance page (nothing is drawn there) and when the strip cannot be drawn.
    pub(super) fn update_preview(&mut self, window_px: [u32; 2]) -> Option<egui::TextureId> {
        if self.ui.page != Page::Appearance {
            return None;
        }
        let g = &self.model.settings.glass;
        let look = preview::Look {
            appearance: g.appearance,
            opacity: g.opacity,
            edge_dark: g.edge_dark,
            blur: g.blur,
            refraction: g.refraction,
            light: !self.applied.0,
            refracting: g.mode == GlassMode::Refraction,
        };
        let ppp = self.window.scale_factor() as f32;
        let logical = ui::preview_size(window_px[0] as f32 / ppp);
        let picture = &self.picture;
        let gpu = &self.gfx.dev.gpu;
        let preview = self.preview.get_or_insert_with(|| {
            let mut p = Preview::new(gpu);
            if let Some(pic) = picture {
                p.set_picture(pic.clone());
            }
            p
        });
        preview.update(gpu, &mut self.renderer, logical, ppp, look)
    }

    /// Brings the glass layer to the plates of the frame just run and puts it under everything egui draws. A layer that
    /// cannot be drawn leaves the window with its veils only.
    fn add_glass_layer(&mut self, shapes: &mut Vec<ClippedShape>, size: [u32; 2], ppp: f32) {
        let Some(glass) = self.glass.as_mut() else {
            return;
        };
        let plates = skin::take(&self.ctx);
        match glass.frame(&self.gfx.dev.gpu, &mut self.renderer, &plates, size, ppp) {
            Ok(layer) => shapes.insert(0, layer),
            Err(e) => log::warn!("glass layer: {e}"),
        }
    }

    /// Transparent on glass, the page colour on the opaque fallback.
    fn clear_colour(&self, pal: &theme::Palette) -> wgpu::Color {
        if self.gfx.is_glass() {
            return wgpu::Color::TRANSPARENT;
        }
        let c = pal.page;
        wgpu::Color {
            r: f64::from(c.r()) / 255.0,
            g: f64::from(c.g()) / 255.0,
            b: f64::from(c.b()) / 255.0,
            a: 1.0,
        }
    }

    pub(super) fn render(&mut self) {
        let size = self.window.inner_size();
        // Minimised: the window has a 0 client size or the 160 x 28 caption of the taskbar (egui's layout asserts on it
        // in debug builds).
        if size.width == 0 || size.height == 0 || self.window.is_minimized() == Some(true) {
            return;
        }
        self.repaint_at = None;
        let pal = self.palette();
        let preview = self.update_preview([size.width, size.height]);
        let raw = self.state.take_egui_input(&self.window);
        let mut actions = Vec::new();
        let full = {
            let view = View {
                settings: &self.model.settings,
                pal,
                status: self.status.as_ref(),
                env: &self.env,
                preview,
            };
            let ui_state = &mut self.ui;
            self.ctx
                .run_ui(raw, |ui| ui::show(ui, ui_state, &view, &mut actions))
        };
        self.state
            .handle_platform_output(&self.window, full.platform_output);

        let mut again = false;
        match full
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.repaint_delay)
        {
            Some(d) if d.is_zero() => again = true,
            Some(d) if d < Duration::from_secs(3600) => self.repaint_at = Some(Instant::now() + d),
            _ => {}
        }
        let mut shapes = full.shapes;
        self.add_glass_layer(
            &mut shapes,
            [size.width, size.height],
            full.pixels_per_point,
        );
        let jobs = self.ctx.tessellate(shapes, full.pixels_per_point);
        let clear = self.clear_colour(&pal);
        if self.gfx.paint(
            &mut self.renderer,
            &jobs,
            full.textures_delta,
            full.pixels_per_point,
            clear,
        ) == Painted::Again
        {
            again = true;
        }
        again |= !actions.is_empty();
        for action in actions {
            self.perform(action);
        }
        if again {
            self.window.request_redraw();
        }
    }
}
