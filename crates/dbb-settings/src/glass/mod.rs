//! The glass settings app's own parts (`docs/settings-glass.md` 4 and 5), used when `dbb-settings-glass.exe` got a glass
//! window (the shared window code is in `gfx`, `app` and `ui`; nothing here runs in the classic app).
//!
//! **Composition (option B).** The window's body is DWM's host-backdrop sprite (`gfx.rs`), made from the full `glass.*`
//! look ([`look`]). Above it:
//!
//! 1. the glass layer ([`layer`]): the plates the UI reported (sidebar, cards, hero, the open dropdown list), cut to the
//!    window ([`pieces`]) and drawn as overlay glass (rim, dark line, film, shadow) by one `dbb_glass::Scene` into a cached
//!    texture, redrawn only when the plates, the look or the size change;
//! 2. egui, which draws that texture as its bottom shape, then the veils, the text and the controls.
//!
//! So the layer shares egui's wgpu device and frame without a pass of its own in the present: it is one more textured
//! quad in the egui pass. A frame that only moves text records no glass pass, and an idle window presents nothing.
//!
//! The window's messages ([`hooks`]) are forwarded as [`WindowMsg`] events and kept in [`Facts`]; P5's refraction pauses
//! on them.

pub mod facts;
mod hooks;
pub mod ink;
mod layer;
pub mod look;
pub mod pieces;

use dbb_glass::Gpu;
use egui::{epaint::ClippedShape, Color32, Pos2, Rect, Shape};
use winit::{event_loop::EventLoopProxy, window::Window};

pub use facts::{Facts, WindowMsg};
use hooks::Hooks;
use ink::Accent;
use layer::GlassLayer;
use look::Look;

use crate::app::UserEvent;
use crate::ui::{skin::Plate, theme};

/// What the glass window draws from: the look, the accent and whether Windows' transparency effects are on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Inputs {
    pub look: Look,
    pub accent: Accent,
    pub effects: bool,
}

/// What a glass window adds to the shared window code.
pub struct Glass {
    layer: GlassLayer,
    look: Look,
    accent: Accent,
    /// Windows' transparency effects are on: with them off there is no glass layer (the sprite is its flat tint).
    effects: bool,
    pub facts: Facts,
    /// The window subclass; none when it could not be installed (the window works without the messages).
    _hooks: Option<Hooks>,
}

impl Glass {
    /// The glass parts of `window`, sized `size` px at `ppp` pixels per point. `renderer` gets the layer's texture; the
    /// window's messages go to `proxy` as [`UserEvent::Window`].
    pub fn new(
        window: &Window,
        gpu: &Gpu,
        renderer: &mut egui_wgpu::Renderer,
        proxy: &EventLoopProxy<UserEvent>,
        inputs: Inputs,
    ) -> Self {
        let size = window.inner_size();
        let sender = proxy.clone();
        let hooks = dbb_win::window::hwnd_of(window).and_then(|hwnd| {
            Hooks::attach(hwnd, move |msg| {
                let _ = sender.send_event(UserEvent::Window(msg));
            })
            .map_err(|e| log::warn!("window hook: {e}"))
            .ok()
        });
        Self {
            layer: GlassLayer::new(
                gpu,
                renderer,
                [size.width, size.height],
                window.scale_factor() as f32,
            ),
            look: inputs.look,
            accent: inputs.accent,
            effects: inputs.effects,
            facts: Facts::default(),
            _hooks: hooks,
        }
    }

    /// The palette of the window in the scheme `dark`.
    pub fn palette(&self, dark: bool) -> theme::Palette {
        theme::glass_palette(
            if dark { 0.0 } else { 1.0 },
            self.accent.color,
            self.accent.highlights,
        )
    }

    /// A new look; `true` when it differs from the one in use.
    pub fn set_look(&mut self, look: Look) -> bool {
        std::mem::replace(&mut self.look, look) != look
    }

    /// A new accent; `true` when it differs from the one in use.
    pub fn set_accent(&mut self, accent: Accent) -> bool {
        std::mem::replace(&mut self.accent, accent) != accent
    }

    /// Transparency effects were switched on or off; `true` when that changes the layer.
    pub fn set_effects(&mut self, on: bool) -> bool {
        std::mem::replace(&mut self.effects, on) != on
    }

    /// The look in use.
    pub fn look(&self) -> Look {
        self.look
    }

    /// Brings the glass layer to this frame's `plates` and draws it when it changed (a window of `size` px at `ppp`). The
    /// result is the shape that shows it: it goes first in egui's shapes, under everything.
    pub fn frame(
        &mut self,
        gpu: &Gpu,
        renderer: &mut egui_wgpu::Renderer,
        plates: &[Plate],
        size: [u32; 2],
        ppp: f32,
    ) -> Result<ClippedShape, String> {
        let pieces = if self.effects {
            pieces::pieces(plates, ppp, size)
        } else {
            Vec::new()
        };
        self.layer
            .sync(gpu, renderer, &pieces, &self.look, size, ppp);
        self.layer.draw(gpu)?;
        let screen = Rect::from_min_size(
            Pos2::ZERO,
            egui::vec2(size[0] as f32 / ppp, size[1] as f32 / ppp),
        );
        Ok(ClippedShape::new(
            screen,
            Shape::image(
                self.layer.texture_id(),
                screen,
                Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            ),
        ))
    }
}
