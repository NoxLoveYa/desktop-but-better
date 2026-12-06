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

const DARK_TEXT: [f32; 3] = [0.07, 0.07, 0.09];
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

#[cfg(test)]
mod tests {
    use super::*;

    fn look(scheme: f32, paint: Paint) -> Look {
        Look {
            scheme,
            paint,
            ..Look::default()
        }
    }

    #[test]
    fn dark_wallpaper_gets_light_text_and_light_wallpaper_dark_text() {
        assert_eq!(choose(0.1, None), Ink::Light);
        assert_eq!(choose(0.9, None), Ink::Dark);
        assert_eq!(choose(0.50, None), Ink::Dark);
        assert_eq!(choose(0.49, None), Ink::Light);
    }

    #[test]
    fn the_ink_in_use_stays_inside_the_band() {
        // Around the middle a slideshow of near-equal pictures does not flip the text.
        for luma in [0.45, 0.50, 0.55] {
            assert_eq!(choose(luma, Some(Ink::Dark)), Ink::Dark, "{luma}");
            assert_eq!(choose(luma, Some(Ink::Light)), Ink::Light, "{luma}");
        }
        // Outside the band it follows.
        assert_eq!(choose(0.40, Some(Ink::Dark)), Ink::Light);
        assert_eq!(choose(0.60, Some(Ink::Light)), Ink::Dark);
    }

    #[test]
    fn the_wallpaper_beats_the_theme_and_the_theme_covers_for_a_wallpaper_that_cannot_be_read() {
        let light_theme = look(1.0, Paint::Glass);
        let dark_theme = look(0.0, Paint::Glass);
        assert_eq!(resolve(&light_theme, Some(Ink::Light), false), Ink::Light);
        assert_eq!(resolve(&dark_theme, Some(Ink::Dark), false), Ink::Dark);
        assert_eq!(resolve(&light_theme, None, false), Ink::Dark);
        assert_eq!(resolve(&dark_theme, None, false), Ink::Light);
    }

    #[test]
    fn a_glass_background_takes_the_glass_scheme_not_the_wallpaper() {
        // Light glass over a dark wallpaper: dark text; dark glass over a light wallpaper: light text.
        assert_eq!(
            resolve(&look(1.0, Paint::Glass), Some(Ink::Light), true),
            Ink::Dark
        );
        assert_eq!(
            resolve(&look(0.0, Paint::Glass), Some(Ink::Dark), true),
            Ink::Light
        );
        // In refraction `scheme` holds the value the backdrop's luma chose (a cross-fade crosses 0.5).
        assert_eq!(resolve(&look(0.49, Paint::Glass), None, true), Ink::Light);
        assert_eq!(resolve(&look(0.5, Paint::Glass), None, true), Ink::Dark);
        // The tint of "transparency off" is a scheme too; high contrast still follows its window colour.
        assert_eq!(
            resolve(&look(1.0, Paint::Tint), Some(Ink::Light), true),
            Ink::Dark
        );
        assert_eq!(
            resolve(
                &look(0.0, Paint::HighContrast([1.0; 3])),
                Some(Ink::Light),
                true
            ),
            Ink::Dark
        );
    }

    #[test]
    fn a_faint_glass_background_leaves_the_text_to_the_wallpaper() {
        let faint = |scheme: f32, opacity: f32, paint: Paint| Look {
            scheme,
            opacity,
            paint,
            ..Look::default()
        };
        // Below the threshold the wallpaper decides, even though the glass scheme says otherwise.
        assert_eq!(
            resolve(&faint(1.0, 0.49, Paint::Glass), Some(Ink::Light), true),
            Ink::Light
        );
        assert_eq!(
            resolve(&faint(0.0, 0.1, Paint::Glass), Some(Ink::Dark), true),
            Ink::Dark
        );
        // Without a readable wallpaper the theme covers.
        assert_eq!(
            resolve(&faint(1.0, 0.1, Paint::Glass), None, true),
            Ink::Dark
        );
        // At the threshold the glass takes over.
        assert_eq!(
            resolve(
                &faint(1.0, GLASS_INK_OPACITY, Paint::Glass),
                Some(Ink::Light),
                true
            ),
            Ink::Dark
        );
        // The tint is opaque whatever `opacity` says; high contrast ignores both.
        assert_eq!(
            resolve(&faint(1.0, 0.0, Paint::Tint), Some(Ink::Light), true),
            Ink::Dark
        );
        assert_eq!(
            resolve(
                &faint(0.0, 0.0, Paint::HighContrast([1.0; 3])),
                Some(Ink::Light),
                true
            ),
            Ink::Dark
        );
    }

    #[test]
    fn high_contrast_follows_the_window_colour_not_the_wallpaper() {
        assert_eq!(
            resolve(
                &look(0.0, Paint::HighContrast([1.0, 1.0, 1.0])),
                Some(Ink::Light),
                false
            ),
            Ink::Dark
        );
        assert_eq!(
            resolve(
                &look(1.0, Paint::HighContrast([0.0, 0.0, 0.0])),
                Some(Ink::Dark),
                false
            ),
            Ink::Light
        );
        assert_eq!(
            shadow_rgba(&look(0.0, Paint::HighContrast([0.0; 3])), Ink::Light)[3],
            0.0
        );
    }

    #[test]
    fn text_and_shadow_are_opposites() {
        assert_eq!(text_rgb(Ink::Light), LIGHT_TEXT);
        assert_eq!(text_rgb(Ink::Dark), DARK_TEXT);
        let l = look(0.0, Paint::Glass);
        assert!(shadow_rgba(&l, Ink::Light)[0] < 0.1 && shadow_rgba(&l, Ink::Dark)[0] > 0.9);
        assert!(shadow_rgba(&l, Ink::Light)[3] > 0.0 && shadow_rgba(&l, Ink::Dark)[3] > 0.0);
    }

    #[test]
    fn the_strip_outline_is_light_on_dark_glass_dark_on_light_and_fades_with_the_glass() {
        let glass = |opacity: f32| Look {
            opacity,
            ..look(0.5, Paint::Glass)
        };
        let hc = [0.9, 0.8, 0.1];
        let (light, dark) = (
            strip_line_rgba(&glass(1.0), Ink::Light, hc),
            strip_line_rgba(&glass(1.0), Ink::Dark, hc),
        );
        assert_eq!(light[..3], [1.0, 1.0, 1.0]);
        assert_eq!(dark[..3], [0.0, 0.0, 0.0]);
        assert!(
            light[3] > 0.0 && dark[3] > 0.0 && light[3] < 0.5 && dark[3] < 0.5,
            "a hairline, not a bar"
        );
        assert!((strip_line_rgba(&glass(0.5), Ink::Light, hc)[3] - light[3] * 0.5).abs() < 1e-6);
        // Opaque tint: not faded.
        assert_eq!(
            strip_line_rgba(&look(1.0, Paint::Tint), Ink::Dark, hc)[3],
            dark[3]
        );
        // High contrast: a solid line in the theme's text colour, whatever the ink and the opacity say.
        for ink in [Ink::Light, Ink::Dark] {
            let l = strip_line_rgba(
                &Look {
                    opacity: 0.1,
                    ..look(1.0, Paint::HighContrast([1.0; 3]))
                },
                ink,
                hc,
            );
            assert_eq!(l, [0.9, 0.8, 0.1, 1.0], "{ink:?}");
        }
    }

    #[test]
    fn a_pressed_plate_is_stronger_than_a_hovered_one() {
        for ink in [Ink::Light, Ink::Dark] {
            let (hover, down) = (plate_rgba(ink, false), plate_rgba(ink, true));
            assert!(
                down[3] > hover[3] && hover[3] > 0.0 && down[3] < 0.5,
                "{ink:?}"
            );
        }
    }
}
