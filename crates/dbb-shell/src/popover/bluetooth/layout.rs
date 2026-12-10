//! The boxes of the Bluetooth popover, what a press belongs to, and the order the focus walks the controls.

use super::super::{pin_box, pin_room, IRect};
use super::switch::{track_in, TRACK_W};
use super::{px, style, BUTTON_H, DEVICE_H, MAX_W, MIN_W};

/// What the user can press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The radio's switch.
    Switch,
    /// A device row that has no button (a click opens the Bluetooth page of the Settings app).
    Row(usize),
    /// The button at the right end of an audio device's row.
    Button(usize),
    /// "Bluetooth settings…".
    Settings,
}

/// The widths (device pixels) the layout needs from the text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Widths {
    /// "Bluetooth".
    pub title: i32,
    /// The widest device name or second line.
    pub name: i32,
    /// The widest button, padding included.
    pub button: i32,
    /// "Bluetooth settings…".
    pub action: i32,
}

/// Where everything is, in glass pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    /// The first row: the title, the radio's switch and the pin button.
    pub header: IRect,
    pub switch: IRect,
    pub pin: IRect,
    /// The separator under the header and the one over the settings row.
    pub separators: [IRect; 2],
    /// The dim line that stands in for the device rows (radio off, no device).
    pub status: Option<IRect>,
    pub rows: Vec<IRect>,
    /// Per row, the button of an audio device.
    pub buttons: Vec<Option<IRect>>,
    pub settings: IRect,
}

impl Layout {
    /// `buttons`: one entry per device row, `true` for a row with a button. `status`: the status line instead of rows.
    pub fn new(dpi: u32, widths: Widths, buttons: &[bool], status: bool) -> Self {
        let (pad, inset) = (px(style::PAD, dpi), px(style::ROW_PAD_X, dpi));
        let icon = px(style::ICON, dpi);
        let gap = px(style::ICON_GAP, dpi);
        let header_min = 2 * (pad + inset) + widths.title + gap + px(TRACK_W, dpi) + pin_room(dpi);
        let rows_min =
            2 * (pad + inset) + icon + gap + widths.name + px(style::HINT_GAP, dpi) + widths.button;
        let action_min = 2 * (pad + inset) + widths.action;
        let w = px(MIN_W, dpi)
            .max(header_min)
            .max(rows_min)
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
        let header = next(px(style::ROW_H, dpi));
        let first = next(px(style::SEPARATOR_H, dpi));
        let status = status.then(|| next(px(style::ROW_H, dpi)));
        let rows: Vec<IRect> = buttons.iter().map(|_| next(px(DEVICE_H, dpi))).collect();
        let second = next(px(style::SEPARATOR_H, dpi));
        let settings = next(px(style::ROW_H, dpi));
        let pin = pin_box(header, dpi);
        let switch = track_in(header, pin.x - gap, dpi);
        let (bw, bh) = (widths.button, px(BUTTON_H, dpi));
        let buttons = rows
            .iter()
            .zip(buttons)
            .map(|(r, has)| {
                has.then(|| IRect {
                    x: r.x + r.w - inset - bw,
                    y: r.y + (r.h - bh) / 2,
                    w: bw,
                    h: bh,
                })
            })
            .collect();
        Self {
            w,
            h: y + pad,
            header,
            switch,
            pin,
            separators: [first, second],
            status,
            rows,
            buttons,
            settings,
        }
    }

    /// The control at a point of the glass. `switch`: the switch can be pressed. `row_clickable(i)`: a click on the row
    /// of device `i` does something (a device without an audio endpoint).
    pub fn target_at(
        &self,
        x: i32,
        y: i32,
        switch: bool,
        row_clickable: impl Fn(usize) -> bool,
    ) -> Option<Target> {
        if switch && self.switch.contains(x, y) {
            return Some(Target::Switch);
        }
        if self.settings.contains(x, y) {
            return Some(Target::Settings);
        }
        if let Some(i) = self
            .buttons
            .iter()
            .position(|b| b.is_some_and(|b| b.contains(x, y)))
        {
            return Some(Target::Button(i));
        }
        self.rows
            .iter()
            .position(|r| r.contains(x, y))
            .filter(|i| row_clickable(*i))
            .map(Target::Row)
    }

    pub fn rect(&self, t: Target) -> IRect {
        match t {
            Target::Switch => self.switch,
            Target::Row(i) => self.rows[i],
            Target::Button(i) => self.buttons[i].unwrap_or(self.rows[i]),
            Target::Settings => self.settings,
        }
    }

    /// The controls in the order Tab and the arrows walk them: the switch (when it can be pressed), the buttons, the
    /// settings row.
    pub fn order(&self, switch: bool) -> Vec<Target> {
        let mut all = Vec::new();
        if switch {
            all.push(Target::Switch);
        }
        all.extend(
            self.buttons
                .iter()
                .enumerate()
                .filter(|(_, b)| b.is_some())
                .map(|(i, _)| Target::Button(i)),
        );
        all.push(Target::Settings);
        all
    }
}

/// Where the focus goes from `focus` by `step` (1 or -1) through `order`, round. Nothing focused: the first for a step
/// forward, the last for a step back.
pub(super) fn step_focus(order: &[Target], focus: Option<Target>, step: i32) -> Option<Target> {
    if order.is_empty() {
        return None;
    }
    let len = order.len() as i32;
    let at = focus
        .and_then(|f| order.iter().position(|t| *t == f))
        .map(|i| i as i32);
    let next = match at {
        Some(i) => (i + step).rem_euclid(len),
        None if step > 0 => 0,
        None => len - 1,
    };
    Some(order[next as usize])
}
