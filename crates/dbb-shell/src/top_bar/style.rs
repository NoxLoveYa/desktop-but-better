//! Colours of the top bar's content (docs/shell-design.md 12a: "text and bar colours follow the scheme, near-black on
//! light, near-white on dark"). Pure: they come from the window's [`Look`].

use crate::glass_window::{Look, Paint};

/// The window title is drawn at about this opacity (`visual-design.md` §2).
pub const TITLE_OPACITY: f32 = 0.70;

const DARK_TEXT: [f32; 3] = [0.07, 0.07, 0.09];
const LIGHT_TEXT: [f32; 3] = [0.97, 0.97, 0.98];

fn luminance(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// Whether the glass under the content is light: the scheme says so, or the high-contrast window colour is.
fn light_ground(look: &Look) -> bool {
    match look.paint {
        Paint::HighContrast(rgb) => luminance(rgb) > 0.5,
        _ => look.scheme >= 0.5,
    }
}

/// The colour of text and glyphs (straight RGB).
pub fn text_rgb(look: &Look) -> [f32; 3] {
    if light_ground(look) {
        DARK_TEXT
    } else {
        LIGHT_TEXT
    }
}

/// The plate under a hovered (or pressed) item: a light veil that brightens it. In high contrast a veil of the text
/// colour, which stays readable on the opaque window colour.
pub fn plate_rgba(look: &Look, pressed: bool) -> [f32; 4] {
    let strength = if pressed { 1.0 } else { 0.62 };
    match look.paint {
        Paint::HighContrast(_) => {
            let t = text_rgb(look);
            [t[0], t[1], t[2], 0.28 * strength]
        }
        _ if light_ground(look) => [1.0, 1.0, 1.0, 0.55 * strength],
        _ => [1.0, 1.0, 1.0, 0.24 * strength],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(scheme: f32, paint: Paint) -> Look {
        Look { scheme, paint, ..Look::default() }
    }

    #[test]
    fn text_is_near_black_on_light_and_near_white_on_dark() {
        assert_eq!(text_rgb(&look(1.0, Paint::Glass)), DARK_TEXT);
        assert_eq!(text_rgb(&look(0.0, Paint::Glass)), LIGHT_TEXT);
        assert_eq!(text_rgb(&look(1.0, Paint::Tint)), DARK_TEXT);
    }

    #[test]
    fn high_contrast_follows_the_window_colour_not_the_scheme() {
        assert_eq!(text_rgb(&look(0.0, Paint::HighContrast([1.0, 1.0, 1.0]))), DARK_TEXT);
        assert_eq!(text_rgb(&look(1.0, Paint::HighContrast([0.0, 0.0, 0.0]))), LIGHT_TEXT);
    }

    #[test]
    fn a_pressed_plate_is_stronger_than_a_hovered_one() {
        for l in [look(1.0, Paint::Glass), look(0.0, Paint::Glass), look(0.0, Paint::HighContrast([0.0; 3]))] {
            let (hover, down) = (plate_rgba(&l, false), plate_rgba(&l, true));
            assert!(down[3] > hover[3] && hover[3] > 0.0, "{l:?}");
        }
    }
}
