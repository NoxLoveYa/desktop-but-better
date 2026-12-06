//! Drawing the battery popover: the plate, the level block, the two read-only rows and the settings row.

use dbb_glass::{Fill, RectF};

use super::super::{pin_room, put_text, IRect, Z_ICON, Z_MARK, Z_PLATE};
use super::{
    detail, glyph_for, mode_text, px, saver_label, style, styles, title, Battery, GlassWindow,
    QuadSpec, CONN_GAP, CONN_ICON, IMAGE_ICON, MODE_LABEL, QUAD_ICON, QUAD_PLATE, QUAD_SEP,
    SAVER_LABEL, SETTINGS_LABEL, TEXT_DETAIL, TEXT_MODE_LABEL, TEXT_MODE_VALUE, TEXT_SAVER_LABEL,
    TEXT_SAVER_VALUE, TEXT_SETTINGS, TEXT_TITLE,
};

impl Battery {
    /// The plate under the settings row while it is hovered or focused. Returns whether it is lit.
    pub(super) fn paint_plate(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) -> bool {
        let dpi = self.dpi;
        let l = &self.layout;
        // The plate under the settings row while it is hovered (or, without a hover, focused), stronger while the button
        // is down on it.
        let plated = self.hover || self.focus;
        if plated {
            win.set_quad(
                QUAD_PLATE,
                solid(
                    Z_PLATE,
                    l.settings.shifted(origin),
                    px(style::ROW_RADIUS, dpi) as f32,
                    pal.plate_of(self.pressed),
                    None,
                ),
            );
        } else {
            win.clear_quad(QUAD_PLATE);
        }
        plated
    }

    /// The level: the battery, the percentage and the state.
    pub(super) fn paint_level(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) {
        let dpi = self.dpi;
        let l = &self.layout;
        let measure = self.measure;
        let (label, hint) = styles(dpi);
        let inset = px(style::ROW_PAD_X, dpi) as f32;
        // The level: the battery, the percentage and the state.
        let room = (l.w - 2 * (px(style::PAD, dpi) + px(style::ROW_PAD_X, dpi))).max(1) as u32;
        let c = l.connection;
        let icon = px(CONN_ICON, dpi) as f32;
        if glyph_for(&self.state).is_some() {
            let rect = RectF {
                x: origin[0] + c.x as f32 + inset,
                y: origin[1] + c.y as f32 + (c.h as f32 - icon) / 2.0,
                w: icon,
                h: icon,
            };
            win.set_quad(
                QUAD_ICON,
                solid(Z_ICON, rect, 0.0, pal.text, Some(IMAGE_ICON)),
            );
        } else {
            win.clear_quad(QUAD_ICON);
        }
        let text_x = c.x as f32 + inset + icon + px(CONN_GAP, dpi) as f32;
        let text_room =
            (room as f32 - icon - px(CONN_GAP, dpi) as f32 - pin_room(dpi) as f32).max(1.0) as u32;
        let (label_h, hint_h) = (measure("0", &label).1, measure("0", &hint).1);
        let top = c.y as f32 + (c.h as f32 - (label_h + hint_h) as f32) / 2.0;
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
    }

    /// The two read-only rows: the label on the left, the value dim on the right.
    pub(super) fn paint_info(&self, win: &mut GlassWindow, origin: [f32; 2], pal: &style::Palette) {
        let dpi = self.dpi;
        let l = &self.layout;
        let measure = self.measure;
        let (label, _) = styles(dpi);
        let inset = px(style::ROW_PAD_X, dpi) as f32;
        // The two read-only rows: the label on the left, the value dim on the right.
        let row_h = measure("0", &label).1;
        let at = |r: IRect| origin[1] + r.y as f32 + (r.h - row_h) as f32 / 2.0;
        let info = |win: &mut GlassWindow,
                    row: Option<IRect>,
                    (label_slot, value_slot): (usize, usize),
                    name: &str,
                    value: &str| match row {
            Some(r) => {
                put_text(
                    win,
                    label_slot,
                    name,
                    label,
                    [origin[0] + r.x as f32 + inset, at(r)],
                    pal.text,
                );
                let value_w = measure(value, &label).0 as f32;
                put_text(
                    win,
                    value_slot,
                    value,
                    label,
                    [origin[0] + (r.x + r.w) as f32 - inset - value_w, at(r)],
                    pal.dim,
                );
            }
            None => {
                put_text(win, label_slot, "", label, [0.0; 2], pal.dim);
                put_text(win, value_slot, "", label, [0.0; 2], pal.dim);
            }
        };
        info(
            win,
            l.mode,
            (TEXT_MODE_LABEL, TEXT_MODE_VALUE),
            MODE_LABEL,
            mode_text(&self.state).unwrap_or(""),
        );
        info(
            win,
            Some(l.saver),
            (TEXT_SAVER_LABEL, TEXT_SAVER_VALUE),
            SAVER_LABEL,
            saver_label(self.state.energy_saver),
        );
    }

    /// The settings row.
    pub(super) fn paint_settings(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
        plated: bool,
    ) {
        let dpi = self.dpi;
        let l = &self.layout;
        let measure = self.measure;
        let (label, _) = styles(dpi);
        let inset = px(style::ROW_PAD_X, dpi) as f32;
        let room = (l.w - 2 * (px(style::PAD, dpi) + px(style::ROW_PAD_X, dpi))).max(1) as u32;
        let row_h = measure("0", &label).1;
        let at = |r: IRect| origin[1] + r.y as f32 + (r.h - row_h) as f32 / 2.0;
        // The settings row.
        let ink = if plated { pal.plate_text } else { pal.text };
        put_text(
            win,
            TEXT_SETTINGS,
            SETTINGS_LABEL,
            label.with_max_width(room),
            [origin[0] + l.settings.x as f32 + inset, at(l.settings)],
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
