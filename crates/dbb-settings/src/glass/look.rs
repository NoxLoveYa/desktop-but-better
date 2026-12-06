//! The look of the glass window as pure numbers: the `glass.*` settings that reach the window (`docs/settings-glass.md`
//! 4.1), mapped to the sprite's [`GlassLook`] and to the glass parameters of the pieces under egui.
//!
//! The mapping is `dbb_glass::look::base_params`, the one the bars and the menus use, so the same settings give the same
//! glass everywhere. It is the same code as the shell's `glass_window::look`; when that moves to `dbb-win` (P0) this file
//! can use it.

use dbb_glass::look::{base_params, SettingsLook};
use dbb_glass::GlassParams;
use dbb_win::comp::GlassLook;

/// Everything of the look the window depends on except sizes and the monitor scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// `glass.appearance`, 0 clear .. 1 frosted.
    pub appearance: f32,
    /// The light veil (the resolved scheme).
    pub light: bool,
    pub edge_dark: f32,
    pub blur: f32,
    pub refraction: f32,
}

impl Look {
    /// The look of the `glass.*` settings in the scheme `dark`. `glass.opacity` is left out, as it always was for this
    /// window: a window at 0 cannot be used to put it back.
    pub fn of(glass: &dbb_config::Glass, dark: bool) -> Self {
        Self {
            appearance: glass.appearance,
            light: !dark,
            edge_dark: glass.edge_dark,
            blur: glass.blur,
            refraction: glass.refraction,
        }
    }

    /// The glass parameters of a piece of `size` px with corner `radius` px on a monitor of `dpi`.
    pub fn base(&self, size: [f32; 2], radius: f32, dpi: u32) -> GlassParams {
        base_params(
            &SettingsLook {
                appearance: self.appearance,
                scheme: if self.light { 1.0 } else { 0.0 },
                opacity: 1.0,
                edge_dark: self.edge_dark,
                blur: self.blur,
                refraction: self.refraction,
                high_contrast: false,
            },
            size,
            radius,
            dpi,
        )
    }

    /// The host-backdrop sprite of the window body: DWM blurs and veils it from the same parameters the overlay pieces
    /// are made from.
    pub fn sprite(&self, size: [f32; 2], radius: f32, dpi: u32) -> GlassLook {
        GlassLook::from_params(&self.base(size, radius, dpi))
    }
}

#[cfg(test)]
mod tests;
