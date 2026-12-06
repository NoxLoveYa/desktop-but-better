//! Drawing the network popover: the plate, the connection block, the Wi-Fi list and the settings row.

use dbb_glass::{Fill, RectF};
use dbb_win::network::{WifiNetwork, MAX_NETWORKS};

use super::super::{pin_room, put_text, IRect, Z_ICON, Z_MARK, Z_PLATE};
use super::layout::header_text;
use super::{
    detail, glyph_for, px, style, styles, title, GlassWindow, Network, QuadSpec, Target, CONN_GAP,
    CONN_ICON, ICON_SPACE, IMAGE_CHECK, IMAGE_CONNECTION, IMAGE_LOCK, IMAGE_SIGNAL, QUAD_CHECK,
    QUAD_CONNECTION, QUAD_LOCK, QUAD_PLATE, QUAD_SEP, QUAD_SIGNAL, SETTINGS_LABEL, TEXT_DETAIL,
    TEXT_HEADER, TEXT_ROW, TEXT_SETTINGS, TEXT_TITLE,
};

impl Network {
    /// The plate under the hovered (or focused) control. Returns that control.
    pub(super) fn paint_plate(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) -> Option<Target> {
        let dpi = self.dpi;
        let l = &self.layout;
        // The plate under the hovered (or, without a hover, focused) control, stronger while the button is down on it.
        let plated = self.hover.or(self.focus);
        match plated {
            Some(t) => {
                let down = self.pressed.as_ref().is_some_and(|(p, _)| *p == t);
                win.set_quad(
                    QUAD_PLATE,
                    solid(
                        Z_PLATE,
                        l.rect(t).shifted(origin),
                        px(style::ROW_RADIUS, dpi) as f32,
                        pal.plate_of(down),
                        None,
                    ),
                );
            }
            None => win.clear_quad(QUAD_PLATE),
        }
        plated
    }

    /// The current connection: its icon, the name, the kind and the reach.
    pub(super) fn paint_connection(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) {
        let dpi = self.dpi;
        let l = &self.layout;
        let measure = self.measure;
        let (label, hint, _) = styles(dpi);
        let inset = px(style::ROW_PAD_X, dpi) as f32;
        // The current connection: its icon, the name, the kind and the reach.
        let room = (l.w - 2 * (px(style::PAD, dpi) + px(style::ROW_PAD_X, dpi))).max(1) as u32;
        let c = l.connection;
        let icon = px(CONN_ICON, dpi) as f32;
        match glyph_for(&self.state) {
            Some(_) => {
                let rect = RectF {
                    x: origin[0] + c.x as f32 + inset,
                    y: origin[1] + c.y as f32 + (c.h as f32 - icon) / 2.0,
                    w: icon,
                    h: icon,
                };
                win.set_quad(
                    QUAD_CONNECTION,
                    solid(Z_ICON, rect, 0.0, pal.text, Some(IMAGE_CONNECTION)),
                );
            }
            None => win.clear_quad(QUAD_CONNECTION),
        }
        let text_x = c.x as f32 + inset + icon + px(CONN_GAP, dpi) as f32;
        let text_room =
            (room as f32 - icon - px(CONN_GAP, dpi) as f32 - pin_room(dpi) as f32).max(1.0) as u32;
        let (label_h, hint_h) = (measure("0", &label).1, measure("0", &hint).1);
        let block = (label_h + hint_h) as f32;
        let top = c.y as f32 + (c.h as f32 - block) / 2.0;
        put_text(
            win,
            TEXT_TITLE,
            &title(&self.state),
            label.with_max_width(text_room),
            [origin[0] + text_x, origin[1] + top],
            pal.text,
        );
        put_text(
            win,
            TEXT_DETAIL,
            &detail(&self.state),
            hint.with_max_width(text_room),
            [origin[0] + text_x, origin[1] + top + label_h as f32],
            pal.dim,
        );
    }

    /// The separators.
    pub(super) fn paint_separators(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) {
        let dpi = self.dpi;
        let l = &self.layout;
        let inset = px(style::ROW_PAD_X, dpi) as f32;
        // The separators.
        for (i, sep) in l.separators.iter().enumerate() {
            let line = IRect {
                x: sep.x + inset as i32,
                y: sep.y + sep.h / 2,
                w: sep.w - 2 * inset as i32,
                h: px(1, dpi).max(1),
            };
            win.set_quad(
                QUAD_SEP + i,
                solid(Z_MARK, line.shifted(origin), 0.0, pal.separator, None),
            );
        }
        for i in l.separators.len()..2 {
            win.clear_quad(QUAD_SEP + i);
        }
    }

    /// The Wi-Fi header.
    pub(super) fn paint_header(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) {
        let dpi = self.dpi;
        let l = &self.layout;
        let measure = self.measure;
        let (_, _, header) = styles(dpi);
        let inset = px(style::ROW_PAD_X, dpi) as f32;
        // The Wi-Fi section.
        match l.header {
            Some(h) => put_text(
                win,
                TEXT_HEADER,
                header_text(&self.state),
                header,
                row_at(origin, inset, h, measure("0", &header).1, 0.0),
                pal.dim,
            ),
            None => put_text(win, TEXT_HEADER, "", header, [0.0; 2], pal.dim),
        }
    }

    /// One row per network, or the placeholder in the first row.
    pub(super) fn paint_networks(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
        plated: Option<Target>,
    ) {
        let l = &self.layout;
        for i in 0..MAX_NETWORKS {
            let (Some(row), Some(n)) = (l.rows.get(i), self.state.networks.get(i)) else {
                self.paint_placeholder(win, origin, pal, i);
                continue;
            };
            self.paint_row(win, origin, pal, plated, i, (row, n));
        }
    }

    /// Slot `i` holds no network: its icons are cleared; the first row of an empty Wi-Fi section says why.
    fn paint_placeholder(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
        i: usize,
    ) {
        let dpi = self.dpi;
        let l = &self.layout;
        let measure = self.measure;
        let (label, _, _) = styles(dpi);
        let inset = px(style::ROW_PAD_X, dpi) as f32;
        let room = (l.w - 2 * (px(style::PAD, dpi) + px(style::ROW_PAD_X, dpi))).max(1) as u32;
        let placeholder = self.placeholder();
        let (text_slot, check, lock, signal) =
            (TEXT_ROW + i, QUAD_CHECK + i, QUAD_LOCK + i, QUAD_SIGNAL + i);
        win.clear_quad(check);
        win.clear_quad(lock);
        win.clear_quad(signal);
        match (i, l.rows.first(), placeholder) {
            (0, Some(row), Some(text)) => put_text(
                win,
                text_slot,
                text,
                label.with_max_width(room),
                row_at(origin, inset, *row, measure("0", &label).1, 0.0),
                pal.dim,
            ),
            _ => put_text(win, text_slot, "", label, [0.0; 2], pal.dim),
        }
    }

    /// The signal icon at the right edge, the padlock left of it and the check of the connected network. Returns the
    /// right edge of the room the name has.
    fn paint_row_marks(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
        i: usize,
        (row, n): (&IRect, &WifiNetwork),
    ) -> f32 {
        let dpi = self.dpi;
        let inset = px(style::ROW_PAD_X, dpi) as f32;
        let side = px(style::ICON, dpi) as f32;
        let (check, lock, signal) = (QUAD_CHECK + i, QUAD_LOCK + i, QUAD_SIGNAL + i);
        // The signal icon at the right edge, the padlock left of it, the name between the check column and them.
        let right = origin[0] + (row.x + row.w) as f32 - inset - side;
        let icon_y = origin[1] + row.y as f32 + (row.h as f32 - side) / 2.0;
        let ink = if n.connected { pal.text } else { pal.dim };
        win.set_quad(
            signal,
            solid(
                Z_ICON,
                RectF {
                    x: right,
                    y: icon_y,
                    w: side,
                    h: side,
                },
                0.0,
                ink,
                Some(IMAGE_SIGNAL + i),
            ),
        );
        let mut name_right = right;
        if n.secured {
            let x = right - side - px(ICON_SPACE, dpi) as f32;
            win.set_quad(
                lock,
                solid(
                    Z_ICON,
                    RectF {
                        x,
                        y: icon_y,
                        w: side,
                        h: side,
                    },
                    0.0,
                    pal.dim,
                    Some(IMAGE_LOCK),
                ),
            );
            name_right = x;
        } else {
            win.clear_quad(lock);
        }
        if n.connected {
            let rect = RectF {
                x: origin[0] + row.x as f32 + inset,
                y: icon_y,
                w: side,
                h: side,
            };
            win.set_quad(check, solid(Z_ICON, rect, 0.0, pal.text, Some(IMAGE_CHECK)));
        } else {
            win.clear_quad(check);
        }
        name_right
    }

    /// The row of network `i`: the check, the name, the padlock and the signal.
    fn paint_row(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
        plated: Option<Target>,
        i: usize,
        (row, n): (&IRect, &WifiNetwork),
    ) {
        let dpi = self.dpi;
        let measure = self.measure;
        let (label, _, _) = styles(dpi);
        let inset = px(style::ROW_PAD_X, dpi) as f32;
        let lead = (px(style::ICON, dpi) + px(style::ICON_GAP, dpi)) as f32;
        let text_slot = TEXT_ROW + i;
        let name_right = self.paint_row_marks(win, origin, pal, i, (row, n));
        let name_x = origin[0] + row.x as f32 + inset + lead;
        let name_room =
            (name_right - px(style::HINT_GAP, dpi) as f32 / 2.0 - name_x).max(1.0) as u32;
        let ink = if plated == Some(Target::Network(i)) {
            pal.plate_text
        } else {
            pal.text
        };
        put_text(
            win,
            text_slot,
            &n.ssid,
            label.with_max_width(name_room),
            [
                name_x,
                row_at(origin, inset, *row, measure("0", &label).1, 0.0)[1],
            ],
            ink,
        );
    }

    /// The settings row.
    pub(super) fn paint_settings(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
        plated: Option<Target>,
    ) {
        let dpi = self.dpi;
        let l = &self.layout;
        let measure = self.measure;
        let (label, _, _) = styles(dpi);
        let inset = px(style::ROW_PAD_X, dpi) as f32;
        let room = (l.w - 2 * (px(style::PAD, dpi) + px(style::ROW_PAD_X, dpi))).max(1) as u32;
        // The settings row.
        let ink = if plated == Some(Target::Settings) {
            pal.plate_text
        } else {
            pal.text
        };
        put_text(
            win,
            TEXT_SETTINGS,
            SETTINGS_LABEL,
            label.with_max_width(room),
            row_at(origin, inset, l.settings, measure("0", &label).1, 0.0),
            ink,
        );
    }
}

/// A solid-filled quad.
fn solid(z: i32, rect: RectF, radius: f32, fill: [f32; 4], image: Option<usize>) -> QuadSpec {
    QuadSpec {
        z,
        rect,
        radius,
        fill: Fill::Solid(fill),
        image,
        opacity: 1.0,
    }
}

/// The top-left corner of a text of height `h` in the row `r`, `dx` in from the row's padding.
fn row_at(origin: [f32; 2], inset: f32, r: IRect, h: i32, dx: f32) -> [f32; 2] {
    [
        origin[0] + r.x as f32 + inset + dx,
        origin[1] + r.y as f32 + (r.h - h) as f32 / 2.0,
    ]
}
