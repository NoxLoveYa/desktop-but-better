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

/// [`palette`] for a menu, with `accent.highlights`: `highlight` (`accent::highlight`) fills the plate of the lit row at
/// alpha 1, hovered or pressed, and the text and glyphs on it take the ink for the accent's luma. High contrast keeps its
/// system colours.
pub fn menu_palette(look: &Look, hc: &Hc, highlight: Option<[f32; 3]>) -> Palette {
    let pal = palette(look, hc);
    match highlight {
        Some([r, g, b]) if !matches!(look.paint, Paint::HighContrast(_)) => Palette {
            plate: [r, g, b, 1.0],
            plate_pressed: [r, g, b, 1.0],
            plate_text: crate::accent::on_accent([r, g, b]),
            ..pal
        },
        _ => pal,
    }
}

/// A colour with its alpha scaled (a disabled row's glyph).
pub fn faded(c: [f32; 4], a: f32) -> [f32; 4] {
    with_alpha(c, a)
}

#[cfg(test)]
mod tests;
