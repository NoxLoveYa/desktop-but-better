//! Colours of the top bar's content. Pure.
//!
//! By default the bar has no background: its text and glyphs sit directly on the wallpaper, so their colour follows what
//! is behind them (macOS does the same). With the optional glass strip (`top_bar.background`) that is opaque enough
//! ([`GLASS_INK_OPACITY`]) the glass scheme decides instead. [`Ink::Light`] is near-white text with a soft dark shadow, for a dark
//! wallpaper; [`Ink::Dark`] is near-black text with a soft light shadow, for a light one. The wallpaper's mean luma
//! under the strip (`dbb_win::wallpaper`) decides, with hysteresis so a slideshow hovering around the middle does not
//! flip the text at every picture. When the wallpaper cannot be read the Windows theme decides: a light theme gets dark
//! text.

use crate::glass_window::{Look, Paint};

/// The window title is drawn at about this opacity (`visual-design.md` §2).
pub const TITLE_OPACITY: f32 = 0.70;

pub(crate) const DARK_TEXT: [f32; 3] = [0.07, 0.07, 0.09];
const LIGHT_TEXT: [f32; 3] = [0.97, 0.97, 0.98];

/// Above this mean luma (gamma-encoded, 0 to 1) a wallpaper takes dark text, below it light text. About where the
/// contrast of white and black text is equal (0.46 gamma = 0.18 linear); a little above, because the soft shadow helps
/// white text more than dark text.
const SWITCH: f32 = 0.50;
/// Half the width of the hysteresis band: the text turns dark above `SWITCH + BAND`, light below `SWITCH - BAND`.
const BAND: f32 = 0.06;

/// The colour family of the text over the wallpaper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    /// Near-white text, dark shadow: the wallpaper is dark.
    Light,
    /// Near-black text, light shadow: the wallpaper is light.
    Dark,
}

/// The ink for a wallpaper of mean luma `luma`, given the ink in use (`None`: the first reading). Inside the band
/// around [`SWITCH`] the ink in use stays.
pub fn choose(luma: f32, current: Option<Ink>) -> Ink {
    match current {
        Some(Ink::Dark) if luma > SWITCH - BAND => Ink::Dark,
        Some(Ink::Light) if luma < SWITCH + BAND => Ink::Light,
        _ if luma >= SWITCH => Ink::Dark,
        _ => Ink::Light,
    }
}

fn luminance(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// Whether the Windows theme asks for dark text: the scheme says light, or the high-contrast window colour is light.
fn theme_wants_dark(look: &Look) -> bool {
    match look.paint {
        Paint::HighContrast(rgb) => luminance(rgb) > 0.5,
        _ => look.scheme >= 0.5,
    }
}

/// From this effective opacity (`look.opacity`, the glass opacity times `top_bar.background_opacity`) a glass background
/// covers the wallpaper enough for the glass scheme to decide the text colour; below it the wallpaper still dominates.
pub const GLASS_INK_OPACITY: f32 = 0.5;

/// The ink to draw with: in high contrast always the theme's (no soft shadows, no guessing); with a glass background
/// (`top_bar.background`) that is opaque enough ([`GLASS_INK_OPACITY`], or the tint of "transparency off", which is
/// opaque) the glass scheme's, which in refraction with `glass.scheme = auto` is the one the backdrop's luma chose
/// (`look.scheme`); otherwise the wallpaper's `sampled` ink, or the theme's when the wallpaper could not be read.
pub fn resolve(look: &Look, sampled: Option<Ink>, background: bool) -> Ink {
    let theme = if theme_wants_dark(look) {
        Ink::Dark
    } else {
        Ink::Light
    };
    let glass_decides =
        background && (matches!(look.paint, Paint::Tint) || look.opacity >= GLASS_INK_OPACITY);
    match look.paint {
        Paint::HighContrast(_) => theme,
        _ if glass_decides => theme,
        _ => sampled.unwrap_or(theme),
    }
}

/// The colour of text and glyphs (straight RGB).
pub fn text_rgb(ink: Ink) -> [f32; 3] {
    match ink {
        Ink::Light => LIGHT_TEXT,
        Ink::Dark => DARK_TEXT,
    }
}

/// The soft shadow under text and glyphs (straight RGBA); invisible in high contrast.
pub fn shadow_rgba(look: &Look, ink: Ink) -> [f32; 4] {
    match (look.paint, ink) {
        (Paint::HighContrast(_), _) => [0.0; 4],
        (_, Ink::Light) => [0.0, 0.0, 0.0, 0.55],
        (_, Ink::Dark) => [1.0, 1.0, 1.0, 0.45],
    }
}

/// The outline along the bottom of the full-width glass strip (straight RGBA): a light hairline on dark glass, a dark one
/// on light glass, as strong as the glass is opaque; on the tint of "transparency off", which is opaque, not faded; in
/// high contrast a solid line in the theme's text colour (`hc_text`: `COLOR_WINDOWTEXT`, read by the caller), not pure
/// black or white.
pub fn strip_line_rgba(look: &Look, ink: Ink, hc_text: [f32; 3]) -> [f32; 4] {
    let (rgb, alpha) = match ink {
        Ink::Light => ([1.0, 1.0, 1.0], 0.30),
        Ink::Dark => ([0.0, 0.0, 0.0], 0.22),
    };
    match look.paint {
        Paint::Glass => [rgb[0], rgb[1], rgb[2], alpha * look.opacity.clamp(0.0, 1.0)],
        Paint::Tint => [rgb[0], rgb[1], rgb[2], alpha],
        Paint::HighContrast(_) => [hc_text[0], hc_text[1], hc_text[2], 1.0],
    }
}

/// The plate under a hovered (or pressed) item: a translucent veil of the opposite family, subtle like macOS's.
pub fn plate_rgba(ink: Ink, pressed: bool) -> [f32; 4] {
    let strength = if pressed { 1.6 } else { 1.0 };
    match ink {
        Ink::Light => [1.0, 1.0, 1.0, 0.17 * strength],
        Ink::Dark => [0.0, 0.0, 0.0, 0.11 * strength],
    }
}

/// [`plate_rgba`] with `accent.highlights` (`highlight` is `accent::highlight`): the plate takes the accent at alpha 0.30
/// hovered and 0.48 pressed instead of the veil; the ink is not changed (a translucent plate keeps the bar's contrast).
pub fn plate_rgba_with(ink: Ink, pressed: bool, highlight: Option<[f32; 3]>) -> [f32; 4] {
    match highlight {
        Some([r, g, b]) => [r, g, b, if pressed { 0.48 } else { 0.30 }],
        None => plate_rgba(ink, pressed),
    }
}

#[cfg(test)]
mod tests;
