//! The look of a menu as numbers (docs/visual-design.md 3): sizes at 100 % scale, and the colours of the text, the
//! hover plate and the lines on a light or a dark glass or in high contrast. Pure, apart from `system_hc`.

use dbb_win::text::TextStyle;
use windows::Win32::Graphics::Gdi::{
    GetSysColor, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOWTEXT,
};

use crate::bar::render::colorref_rgb;
use crate::glass_window::{Look, Paint};

// Sizes at 100 % scale, in device pixels [U: taste; radii are the owner's, visual-design 3].
/// Corner radius of the glass.
pub const RADIUS: i32 = 14;
/// Corner radius of the hover plate.
pub const ROW_RADIUS: i32 = 9;
/// Space between the glass edge and the rows.
pub const PAD: i32 = 6;
pub const ROW_H: i32 = 28;
pub const HEADER_H: i32 = 26;
pub const SEPARATOR_H: i32 = 11;
/// Space between the plate's edge and the row's content.
pub const ROW_PAD_X: i32 = 10;
/// The leading column (glyph or check mark) and its distance to the label.
pub const ICON: i32 = 16;
pub const ICON_GAP: i32 = 8;
/// The submenu chevron and its distance to the content on its left.
pub const CHEVRON: i32 = 14;
pub const CHEVRON_GAP: i32 = 6;
/// Least space between a label and its shortcut hint.
pub const HINT_GAP: i32 = 24;
pub const MIN_WIDTH: i32 = 190;
pub const MAX_WIDTH: i32 = 400;
pub const LABEL_PX: u32 = 13;
pub const HINT_PX: u32 = 12;
pub const HEADER_PX: u32 = 12;
/// The transparent film around the glass (the shadow's room).
pub const MARGIN: i32 = 12;
/// Distance from the anchor (dock item, top bar item) to the menu.
pub const ANCHOR_GAP: i32 = 6;
/// How far a submenu overlaps its parent.
pub const SUBMENU_OVERLAP: i32 = 4;
/// Hover delay before a submenu opens or closes [U: about 200 ms].
pub const SUBMENU_DELAY_MS: u32 = 200;

/// `px` at 100 % scale as device pixels at `dpi` (96 = 100 %), to the nearest pixel.
pub fn px(v: i32, dpi: u32) -> i32 {
    ((i64::from(v) * i64::from(dpi.max(1)) + 48) / 96) as i32
}

/// The three text styles of a menu at `dpi`.
pub struct Styles {
    pub label: TextStyle,
    pub hint: TextStyle,
    pub header: TextStyle,
}

pub fn styles(dpi: u32) -> Styles {
    let size = |base: u32| px(base as i32, dpi).max(1) as u32;
    Styles {
        label: TextStyle::regular(size(LABEL_PX)),
        hint: TextStyle::regular(size(HINT_PX)),
        header: TextStyle::semibold(size(HEADER_PX)),
    }
}

/// The system colours high contrast uses (straight RGBA).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hc {
    pub text: [f32; 4],
    pub highlight: [f32; 4],
    pub highlight_text: [f32; 4],
    pub gray: [f32; 4],
}

/// The colours of the current high-contrast theme.
pub fn system_hc() -> Hc {
    let c = |index| {
        // SAFETY: a plain call.
        let [r, g, b] = colorref_rgb(unsafe { GetSysColor(index) });
        [r, g, b, 1.0]
    };
    Hc {
        text: c(COLOR_WINDOWTEXT),
        highlight: c(COLOR_HIGHLIGHT),
        highlight_text: c(COLOR_HIGHLIGHTTEXT),
        gray: c(COLOR_GRAYTEXT),
    }
}

/// Straight RGBA colours of everything a menu draws on its glass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub text: [f32; 4],
    /// Shortcut hints and headers.
    pub dim: [f32; 4],
    pub disabled: [f32; 4],
    /// The hover plate and the text on it.
    pub plate: [f32; 4],
    /// The plate under an item that is pressed.
    pub plate_pressed: [f32; 4],
    pub plate_text: [f32; 4],
    pub separator: [f32; 4],
}

impl Palette {
    /// The plate of a hovered or focused item, or (`pressed`) of a pressed one.
    pub fn plate_of(&self, pressed: bool) -> [f32; 4] {
        if pressed {
            self.plate_pressed
        } else {
            self.plate
        }
    }
}

/// How much stronger the plate of a pressed item is than a hovered one's (the top bar's).
const PRESSED_FACTOR: f32 = 1.6;

fn with_alpha(c: [f32; 4], a: f32) -> [f32; 4] {
    [c[0], c[1], c[2], c[3] * a]
}

/// The palette for `look`: white text and a white plate on a dark veil, black on a light one [U: taste]; in high
/// contrast the system's text, highlight and gray text colours.
pub fn palette(look: &Look, hc: &Hc) -> Palette {
    if let Paint::HighContrast(_) = look.paint {
        return Palette {
            text: hc.text,
            dim: hc.gray,
            disabled: hc.gray,
            plate: hc.highlight,
            plate_pressed: hc.highlight,
            plate_text: hc.highlight_text,
            separator: hc.text,
        };
    }
    // The plate is the top bar's (`top_bar::style::plate_rgba`: 0.17 white, 0.11 black, 1.6 times that pressed), so an item
    // looks the same under the pointer in the bar, a menu and a popover.
    let (ink, plate, line) = if look.scheme < 0.5 {
        ([1.0, 1.0, 1.0], 0.17, 0.16)
    } else {
        ([0.0, 0.0, 0.0], 0.11, 0.12)
    };
    let c = |a: f32| [ink[0], ink[1], ink[2], a];
    Palette {
        text: c(0.92),
        dim: c(0.55),
        disabled: c(0.35),
        plate: c(plate),
        plate_pressed: c(plate * PRESSED_FACTOR),
        plate_text: c(0.95),
        separator: c(line),
    }
}

/// A colour with its alpha scaled (a disabled row's glyph).
pub fn faded(c: [f32; 4], a: f32) -> [f32; 4] {
    with_alpha(c, a)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hc() -> Hc {
        Hc {
            text: [1.0, 1.0, 0.0, 1.0],
            highlight: [0.0, 1.0, 1.0, 1.0],
            highlight_text: [0.0, 0.0, 0.0, 1.0],
            gray: [0.5, 0.5, 0.5, 1.0],
        }
    }

    #[test]
    fn px_scales_to_the_nearest_pixel() {
        assert_eq!(px(14, 96), 14);
        assert_eq!(px(14, 144), 21);
        assert_eq!(px(9, 120), 11); // 11.25
        assert_eq!(px(28, 192), 56);
    }

    #[test]
    fn text_styles_follow_the_scale() {
        let s = styles(144);
        assert_eq!((s.label.px, s.hint.px, s.header.px), (20, 18, 18));
        assert_eq!(styles(96).label.px, 13);
    }

    #[test]
    fn a_dark_veil_gets_light_ink_and_a_light_veil_dark_ink() {
        let dark = palette(
            &Look {
                scheme: 0.0,
                ..Look::default()
            },
            &hc(),
        );
        let light = palette(
            &Look {
                scheme: 1.0,
                ..Look::default()
            },
            &hc(),
        );
        assert!(dark.text[0] > 0.9 && light.text[0] < 0.1);
        assert!(dark.dim[3] < dark.text[3] && dark.disabled[3] < dark.dim[3]);
        assert!(light.plate[3] > 0.0 && light.plate[3] < light.text[3]);
    }

    /// The menus' and popovers' plate is the top bar's, hovered and pressed: one look under the pointer everywhere.
    #[test]
    fn the_plate_is_the_top_bars_plate_hovered_and_pressed() {
        use crate::top_bar::style::{plate_rgba, Ink};
        for (scheme, ink) in [(0.0, Ink::Light), (1.0, Ink::Dark)] {
            let p = palette(
                &Look {
                    scheme,
                    ..Look::default()
                },
                &hc(),
            );
            let close =
                |a: [f32; 4], b: [f32; 4]| a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-6);
            assert!(
                close(p.plate_of(false), plate_rgba(ink, false)),
                "{scheme}: {:?}",
                p.plate
            );
            assert!(
                close(p.plate_of(true), plate_rgba(ink, true)),
                "{scheme}: {:?}",
                p.plate_pressed
            );
            assert!(p.plate_pressed[3] > p.plate[3]);
        }
        let look = Look {
            paint: Paint::HighContrast([0.0; 3]),
            ..Look::default()
        };
        let hc_pal = palette(&look, &hc());
        assert_eq!(
            (hc_pal.plate_of(false), hc_pal.plate_of(true)),
            (hc().highlight, hc().highlight)
        );
    }

    #[test]
    fn high_contrast_uses_the_system_colours() {
        let look = Look {
            paint: Paint::HighContrast([0.0, 0.0, 0.0]),
            ..Look::default()
        };
        let p = palette(&look, &hc());
        assert_eq!(p.text, hc().text);
        assert_eq!(p.plate, hc().highlight);
        assert_eq!(p.plate_text, hc().highlight_text);
        assert_eq!((p.dim, p.disabled), (hc().gray, hc().gray));
    }
}
