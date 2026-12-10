//! The pieces every popover shares: the integer rectangle, text measuring and placing, the accent fill, the pin button's box and
//! the plan of the one window.

use dbb_glass::RectF;
use dbb_win::{
    backdrop::Rect,
    text::{self, TextStyle},
};

use super::Z_TEXT;
use crate::glass_window::{GlassWindow, Look, Paint, TextSpec};
use crate::menu::style::{self, Hc};
use crate::popup::Plan;

/// An integer rectangle (x, y, width, height), relative to the glass's top-left corner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl IRect {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    /// The same box moved into window pixels (`origin`: the glass's top-left in the window).
    pub fn shifted(&self, origin: [f32; 2]) -> RectF {
        RectF {
            x: origin[0] + self.x as f32,
            y: origin[1] + self.y as f32,
            w: self.w as f32,
            h: self.h as f32,
        }
    }

    pub fn centre(&self) -> [f32; 2] {
        [
            self.x as f32 + self.w as f32 / 2.0,
            self.y as f32 + self.h as f32 / 2.0,
        ]
    }
}

/// What measures text for a popover's layout: [`measure`] in the product, fixed widths in the tests (GDI measuring on
/// several test threads at once is not stable).
pub type Measurer = fn(&str, &TextStyle) -> (i32, i32);

/// The padded size of `text` as an image, from GDI; a rough guess when GDI refuses.
pub fn measure(s: &str, style: &TextStyle) -> (i32, i32) {
    match text::measure(s, *style) {
        Ok(m) => (m.size[0] as i32, m.size[1] as i32),
        Err(_) => (
            s.chars().count() as i32 * style.px as i32 / 2 + 4,
            style.px as i32 + 5,
        ),
    }
}

/// Text slot `slot` with its image's top-left at `origin` (window pixels).
pub fn put_text(
    win: &mut GlassWindow,
    slot: usize,
    s: &str,
    style: TextStyle,
    origin: [f32; 2],
    colour: [f32; 4],
) {
    if s.is_empty() {
        win.clear_text(slot);
        return;
    }
    let spec = TextSpec {
        text: s,
        style,
        origin,
        colour,
        z: Z_TEXT,
        opacity: 1.0,
        shadow_colour: [0.0; 4],
    };
    if win.set_text(slot, &spec).is_err() {
        win.clear_text(slot);
    }
}

/// Text slot `slot` centred on `centre` (window pixels); `size`: the measured size of `s` in `style`.
pub fn put_text_centred(
    win: &mut GlassWindow,
    slot: usize,
    s: &str,
    style: TextStyle,
    size: (i32, i32),
    centre: [f32; 2],
    colour: [f32; 4],
) {
    let (w, h) = size;
    let origin = [
        (centre[0] - w as f32 / 2.0).round(),
        (centre[1] - h as f32 / 2.0).round(),
    ];
    put_text(win, slot, s, style, origin, colour);
}

/// The fill of "today" and the ink on it: `accent.color` (`crate::accent`) and the ink for its luma, or the system's
/// highlight colours in high contrast.
pub fn accent(look: &Look, hc: &Hc) -> ([f32; 4], [f32; 4]) {
    if let Paint::HighContrast(_) = look.paint {
        (hc.highlight, hc.highlight_text)
    } else {
        let [r, g, b] = crate::accent::rgb();
        ([r, g, b, 1.0], crate::accent::on_accent([r, g, b]))
    }
}

/// The pin button's side, the room between it and the control left of it, and its distance from the row's right end, at
/// 100 % scale [U: taste]. The button's glyph is two thirds of its side.
pub(crate) const PIN_BTN: i32 = 24;
pub(crate) const PIN_GAP: i32 = 4;

/// The pin button at the right end of `row` (glass pixels), centred on the row's height.
pub(crate) fn pin_box(row: IRect, dpi: u32) -> IRect {
    let side = style::px(PIN_BTN, dpi);
    IRect {
        x: row.x + row.w - side,
        y: row.y + (row.h - side) / 2,
        w: side,
        h: side,
    }
}

/// The width the first row of a layout leaves for the pin button: the button and its gap.
pub(crate) fn pin_room(dpi: u32) -> i32 {
    style::px(PIN_BTN, dpi) + style::px(PIN_GAP, dpi)
}

/// The plan of a popover's one window: `glass` with the menus' corner radius and film.
pub fn plan(glass: Rect, dpi: u32) -> Plan {
    Plan {
        glass,
        radius: style::px(style::RADIUS, dpi),
        margin: style::px(style::MARGIN, dpi),
    }
}
