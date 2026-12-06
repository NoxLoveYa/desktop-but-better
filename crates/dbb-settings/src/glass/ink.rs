//! The accent of the glass window: `accent.color` and `accent.highlights` resolved the way the shell resolves them
//! (`docs/settings-glass.md` 5.3), as colours for the palette.

use dbb_config::AccentColor;
use egui::Color32;

use crate::ui::theme::ACCENT;

/// The accent as the palette takes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Accent {
    pub color: Color32,
    /// `accent.highlights`: the selected sidebar row is the accent.
    pub highlights: bool,
}

impl Accent {
    /// `settings` with `system`, the Windows accent (`SystemWatch::accent`); `None` (it could not be read) gives the dbb
    /// blue, like `default`.
    pub fn resolve(settings: &dbb_config::Accent, system: Option<[u8; 3]>) -> Self {
        let color = match settings.color {
            AccentColor::Default => ACCENT,
            AccentColor::System => system.map_or(ACCENT, |[r, g, b]| Color32::from_rgb(r, g, b)),
            AccentColor::Rgb([r, g, b]) => Color32::from_rgb(r, g, b),
        };
        Self {
            color,
            highlights: settings.highlights,
        }
    }
}

impl Default for Accent {
    fn default() -> Self {
        Self {
            color: ACCENT,
            highlights: false,
        }
    }
}

#[cfg(test)]
mod tests;
