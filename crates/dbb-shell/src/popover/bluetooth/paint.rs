//! Drawing the Bluetooth popover: the plate under the lit control, the title and the switch, the device rows with their
//! buttons (or the one status line), and the settings row.

use dbb_glass::{Alpha, Fill, RectF};
use dbb_win::glyph;

use super::super::{accent, put_text, put_text_centred, IRect, Z_ICON, Z_MARK, Z_PLATE};
use super::switch::knob_in;
use super::{
    detail, device_label, px, style, styles, Bluetooth, GlassWindow, Look, QuadSpec, Target,
    IMAGE_ICON, MAX_ROWS, QUAD_BUTTON, QUAD_ICON, QUAD_KNOB, QUAD_PLATE, QUAD_SEP, QUAD_TRACK,
    SETTINGS_LABEL, TEXT_BUTTON, TEXT_DETAIL, TEXT_NAME, TEXT_SETTINGS, TEXT_STATUS, TEXT_TITLE,
    TITLE,
};
use crate::bluetooth::{kind_glyph, status_line, switch_enabled};

/// How far the lit switch's plate reaches past the track, at 100 % scale.
const HALO: i32 = 3;

impl Bluetooth {
    /// Uploads the kind glyph of each device row (only what changed).
    pub(super) fn set_glyphs(&mut self, win: &mut GlassWindow) {
        let size = px(style::ICON, self.dpi).max(1) as u32;
        for (i, d) in self.state.devices.iter().enumerate() {
            let g = kind_glyph(d.kind);
            if self.uploaded[i] == Some((g, size)) {
                continue;
            }
            if let Some(img) = glyph::rasterize(g, size) {
                match win.set_image(IMAGE_ICON + i, &img.rgba, size, size, Alpha::Straight) {
                    Ok(()) => self.uploaded[i] = Some((g, size)),
                    Err(e) => log::warn!("bluetooth popover: glyph {g:?}: {e}"),
                }
            }
        }
    }

    /// The plate under the hovered (or focused) switch, row or settings row. Returns that control.
    pub(super) fn paint_plate(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) -> Option<Target> {
        let plated = self.hover.or(self.focus);
        // A button lights its own pill.
        let plate = plated.filter(|t| !matches!(t, Target::Button(_)));
        let Some(t) = plate else {
            win.clear_quad(QUAD_PLATE);
            return plated;
        };
        let down = self.pressed.as_ref().is_some_and(|(p, _)| *p == t);
        let (rect, radius) = if t == Target::Switch {
            let halo = px(HALO, self.dpi);
            let r = self.layout.switch;
            (
                IRect {
                    x: r.x - halo,
                    y: r.y - halo,
                    w: r.w + 2 * halo,
                    h: r.h + 2 * halo,
                },
                (r.h + 2 * halo) as f32 / 2.0,
            )
        } else {
            (self.layout.rect(t), px(style::ROW_RADIUS, self.dpi) as f32)
        };
        win.set_quad(
            QUAD_PLATE,
            solid(
                Z_PLATE,
                rect.shifted(origin),
                radius,
                pal.plate_of(down),
                None,
            ),
        );
        plated
    }

    /// The title, the radio's switch (track and knob).
    pub(super) fn paint_header(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        (look, pal): (&Look, &style::Palette),
    ) {
        let dpi = self.dpi;
        let (label, _) = styles(dpi);
        let inset = px(style::ROW_PAD_X, dpi) as f32;
        let h = self.layout.header;
        let text_h = (self.measure)("0", &label).1;
        put_text(
            win,
            TEXT_TITLE,
            TITLE,
            label,
            [
                origin[0] + h.x as f32 + inset,
                origin[1] + h.y as f32 + (h.h - text_h) as f32 / 2.0,
            ],
            pal.text,
        );
        let (on, enabled) = (self.switch.shown(&self.state), switch_enabled(&self.state));
        let (accent, on_accent) = accent(look, &self.hc);
        let (mut track, mut knob) = if on {
            (accent, on_accent)
        } else {
            (style::faded(pal.text, 0.30), pal.text)
        };
        if !enabled {
            track = style::faded(track, 0.5);
            knob = style::faded(knob, 0.6);
        }
        let t = self.layout.switch;
        win.set_quad(
            QUAD_TRACK,
            solid(Z_MARK, t.shifted(origin), t.h as f32 / 2.0, track, None),
        );
        let k = knob_in(t, on, dpi);
        win.set_quad(
            QUAD_KNOB,
            solid(Z_ICON, k.shifted(origin), k.h as f32 / 2.0, knob, None),
        );
    }

    /// The two separators.
    pub(super) fn paint_separators(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) {
        let inset = px(style::ROW_PAD_X, self.dpi);
        for (i, sep) in self.layout.separators.iter().enumerate() {
            let line = IRect {
                x: sep.x + inset,
                y: sep.y + sep.h / 2,
                w: sep.w - 2 * inset,
                h: px(1, self.dpi).max(1),
            };
            win.set_quad(
                QUAD_SEP + i,
                solid(Z_MARK, line.shifted(origin), 0.0, pal.separator, None),
            );
        }
    }

    /// The status line, or the device rows.
    pub(super) fn paint_body(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
        plated: Option<Target>,
    ) {
        let (label, _) = styles(self.dpi);
        let inset = px(style::ROW_PAD_X, self.dpi) as f32;
        match (self.layout.status, status_line(&self.state)) {
            (Some(row), Some(line)) => put_text(
                win,
                TEXT_STATUS,
                line,
                label.with_max_width((row.w as f32 - 2.0 * inset).max(1.0) as u32),
                [
                    origin[0] + row.x as f32 + inset,
                    origin[1] + row.y as f32 + (row.h - (self.measure)("0", &label).1) as f32 / 2.0,
                ],
                pal.dim,
            ),
            _ => put_text(win, TEXT_STATUS, "", label, [0.0; 2], pal.dim),
        }
        for i in 0..MAX_ROWS {
            if i < self.state.devices.len() {
                self.paint_device(win, origin, pal, plated, i);
            } else {
                win.clear_quad(QUAD_ICON + i);
                win.clear_quad(QUAD_BUTTON + i);
                let (label, hint) = styles(self.dpi);
                put_text(win, TEXT_NAME + i, "", label, [0.0; 2], pal.dim);
                put_text(win, TEXT_DETAIL + i, "", hint, [0.0; 2], pal.dim);
                put_text(win, TEXT_BUTTON + i, "", hint, [0.0; 2], pal.dim);
            }
        }
    }

    /// One device: its kind glyph, name, second line, and the button of an audio device.
    fn paint_device(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
        plated: Option<Target>,
        i: usize,
    ) {
        let dpi = self.dpi;
        let (label, hint) = styles(dpi);
        let (row, d) = (self.layout.rows[i], &self.state.devices[i]);
        let inset = px(style::ROW_PAD_X, dpi) as f32;
        let side = px(style::ICON, dpi) as f32;
        let lit = plated == Some(Target::Row(i));
        let icon_ink = match (lit, d.connected) {
            (true, _) => pal.plate_text,
            (false, true) => pal.text,
            (false, false) => pal.dim,
        };
        win.set_quad(
            QUAD_ICON + i,
            solid(
                Z_ICON,
                RectF {
                    x: origin[0] + row.x as f32 + inset,
                    y: origin[1] + row.y as f32 + (row.h as f32 - side) / 2.0,
                    w: side,
                    h: side,
                },
                0.0,
                icon_ink,
                Some(IMAGE_ICON + i),
            ),
        );
        let name_x = origin[0] + row.x as f32 + inset + side + px(style::ICON_GAP, dpi) as f32;
        let right = self.layout.buttons[i].map_or((row.x + row.w) as f32 - inset, |b| {
            b.x as f32 - px(style::HINT_GAP, dpi) as f32 / 2.0
        });
        let room = (origin[0] + right - name_x).max(1.0) as u32;
        let (label_h, hint_h) = ((self.measure)("0", &label).1, (self.measure)("0", &hint).1);
        let top = origin[1] + row.y as f32 + (row.h - label_h - hint_h) as f32 / 2.0;
        let (name_ink, detail_ink) = if lit {
            (pal.plate_text, pal.plate_text)
        } else {
            (pal.text, pal.dim)
        };
        put_text(
            win,
            TEXT_NAME + i,
            &device_label(d),
            label.with_max_width(room),
            [name_x, top],
            name_ink,
        );
        put_text(
            win,
            TEXT_DETAIL + i,
            &detail(d),
            hint.with_max_width(room),
            [name_x, top + label_h as f32],
            detail_ink,
        );
        self.paint_button(win, origin, pal, i);
    }

    /// The button of audio device `i` (its pill and text), or nothing.
    fn paint_button(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
        i: usize,
    ) {
        let (_, hint) = styles(self.dpi);
        let (Some(rect), Some(button)) = (self.layout.buttons[i], self.button(i)) else {
            win.clear_quad(QUAD_BUTTON + i);
            put_text(win, TEXT_BUTTON + i, "", hint, [0.0; 2], pal.text);
            return;
        };
        let target = Target::Button(i);
        let lit = self.hover == Some(target) || self.focus == Some(target);
        let down = self.pressed.as_ref().is_some_and(|(p, _)| *p == target);
        let fill = if lit {
            pal.plate_of(down)
        } else {
            style::faded(pal.plate, 0.7)
        };
        win.set_quad(
            QUAD_BUTTON + i,
            solid(
                Z_MARK,
                rect.shifted(origin),
                rect.h as f32 / 2.0,
                fill,
                None,
            ),
        );
        let size = (self.measure)(button.label(), &hint);
        let [cx, cy] = rect.centre();
        put_text_centred(
            win,
            TEXT_BUTTON + i,
            button.label(),
            hint,
            size,
            [origin[0] + cx, origin[1] + cy],
            pal.text,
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
        let (label, _) = styles(self.dpi);
        let row = self.layout.settings;
        let inset = px(style::ROW_PAD_X, self.dpi) as f32;
        let ink = if plated == Some(Target::Settings) {
            pal.plate_text
        } else {
            pal.text
        };
        put_text(
            win,
            TEXT_SETTINGS,
            SETTINGS_LABEL,
            label.with_max_width((row.w as f32 - 2.0 * inset).max(1.0) as u32),
            [
                origin[0] + row.x as f32 + inset,
                origin[1] + row.y as f32 + (row.h - (self.measure)("0", &label).1) as f32 / 2.0,
            ],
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
