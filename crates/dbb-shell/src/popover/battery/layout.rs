//! The boxes of the battery popover.

use super::super::{pin_box, pin_room, IRect};
use super::{px, style, CONN_GAP, CONN_H, CONN_ICON, MAX_W, MIN_W};

/// The widths (device pixels) the layout needs from the text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Widths {
    /// The wider of the two lines of the level block.
    pub connection: i32,
    /// "Power mode" and "Energy saver".
    pub label: i32,
    /// The widest value: the mode's name, "On", "Off".
    pub value: i32,
    /// "Power settings…".
    pub action: i32,
}

/// Where everything is, in glass pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    pub connection: IRect,
    pub separators: [IRect; 2],
    /// `None` until the system told the power mode.
    pub mode: Option<IRect>,
    pub saver: IRect,
    pub settings: IRect,
    /// The pin button, at the right end of the level block.
    pub pin: IRect,
}

impl Layout {
    /// `mode`: the power mode is known, so its row is made.
    pub fn new(dpi: u32, widths: Widths, mode: bool) -> Self {
        let (pad, inset) = (px(style::PAD, dpi), px(style::ROW_PAD_X, dpi));
        let sides = 2 * (pad + inset);
        let conn_min =
            sides + px(CONN_ICON, dpi) + px(CONN_GAP, dpi) + widths.connection + pin_room(dpi);
        let info_min = sides + widths.label + px(style::HINT_GAP, dpi) + widths.value;
        let action_min = sides + widths.action;
        let w = px(MIN_W, dpi)
            .max(conn_min)
            .max(info_min)
            .max(action_min)
            .min(px(MAX_W, dpi).max(px(MIN_W, dpi)));

        let mut y = pad;
        let mut next = |h: i32| {
            let r = IRect {
                x: pad,
                y,
                w: w - 2 * pad,
                h,
            };
            y += h;
            r
        };
        let connection = next(px(CONN_H, dpi));
        let sep1 = next(px(style::SEPARATOR_H, dpi));
        let mode = mode.then(|| next(px(style::ROW_H, dpi)));
        let saver = next(px(style::ROW_H, dpi));
        let sep2 = next(px(style::SEPARATOR_H, dpi));
        let settings = next(px(style::ROW_H, dpi));
        Self {
            w,
            h: y + pad,
            connection,
            separators: [sep1, sep2],
            mode,
            saver,
            settings,
            pin: pin_box(connection, dpi),
        }
    }

    /// Whether a point of the glass is on the one control, the settings row.
    pub fn on_settings(&self, x: i32, y: i32) -> bool {
        self.settings.contains(x, y)
    }
}
