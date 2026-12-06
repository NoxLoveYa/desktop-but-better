//! Drawing the volume popover: the plate, the mute button, the slider, the level, the device list and the settings row.

use dbb_glass::{Fill, RectF};

use super::super::{put_text, IRect, Z_ICON, Z_MARK, Z_PLATE};
use super::layout::{thumb_size, thumb_x};
use super::{
    faded, px, style, styles, GlassWindow, QuadSpec, Target, Volume, HEADER, IMAGE_CHECK,
    IMAGE_MUTE, MAX_DEVICES, MUTE_ICON, NO_DEVICE, QUAD_CHECK, QUAD_FILL, QUAD_MUTE, QUAD_PLATE,
    QUAD_SEP, QUAD_THUMB, QUAD_TRACK, SETTINGS_LABEL, TEXT_DEVICE, TEXT_HEADER, TEXT_PERCENT,
    TEXT_SETTINGS, THUMB,
};

impl Volume {
    /// The plate under the hovered (or focused) button or row. Returns the target it is under.
    pub(super) fn paint_plate(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) -> Option<Target> {
        let dpi = self.dpi;
        let l = &self.layout;
        // The plate under the hovered (or, without a hover, focused) button or row, stronger while the button is down on
        // it. The slider has none: its thumb grows under the pointer and takes the accent when focused or held.
        let plated = self.hover.or(self.focus).filter(|t| *t != Target::Track);
        match plated {
            Some(t) => {
                let down = self.pressed == Some(t);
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

    /// The mute button's speaker.
    pub(super) fn paint_mute(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
        plated: Option<Target>,
    ) {
        let dpi = self.dpi;
        let l = &self.layout;
        // The mute button's speaker.
        let icon = px(MUTE_ICON, dpi) as f32;
        let c = l.mute.centre();
        let icon_rect = RectF {
            x: origin[0] + c[0] - icon / 2.0,
            y: origin[1] + c[1] - icon / 2.0,
            w: icon,
            h: icon,
        };
        let icon_ink = if plated == Some(Target::Mute) {
            pal.plate_text
        } else {
            pal.text
        };
        win.set_quad(
            QUAD_MUTE,
            solid(Z_ICON, icon_rect, 0.0, icon_ink, Some(IMAGE_MUTE)),
        );
    }

    /// The track, its filled part and the thumb.
    pub(super) fn paint_track(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
        accent: [f32; 4],
    ) {
        let dpi = self.dpi;
        let l = &self.layout;
        // The track, its filled part and the thumb.
        let t = l.track;
        let percent = self.state.percent();
        let filled = if self.state.muted { pal.dim } else { accent };
        win.set_quad(
            QUAD_TRACK,
            solid(
                Z_MARK,
                t.shifted(origin),
                t.h as f32 / 2.0,
                faded(pal.text, 0.22),
                None,
            ),
        );
        let cx = thumb_x(percent, t.x, t.w);
        let fill_w = (cx - t.x as f32).max(0.0);
        if fill_w > 0.0 {
            let fill = RectF {
                x: origin[0] + t.x as f32,
                y: origin[1] + t.y as f32,
                w: fill_w,
                h: t.h as f32,
            };
            win.set_quad(
                QUAD_FILL,
                solid(Z_MARK + 1, fill, t.h as f32 / 2.0, filled, None),
            );
        } else {
            win.clear_quad(QUAD_FILL);
        }
        let thumb = thumb_size(
            px(THUMB, dpi),
            self.hover == Some(Target::Track) || self.dragging,
        ) as f32;
        let ty = t.y as f32 + t.h as f32 / 2.0;
        let thumb_rect = RectF {
            x: origin[0] + cx - thumb / 2.0,
            y: origin[1] + ty - thumb / 2.0,
            w: thumb,
            h: thumb,
        };
        let ring = self.focus == Some(Target::Track) || self.dragging;
        let thumb_fill = if ring { accent } else { pal.text };
        win.set_quad(
            QUAD_THUMB,
            solid(Z_ICON, thumb_rect, thumb / 2.0, thumb_fill, None),
        );
    }

    /// The level, right-aligned in its box.
    pub(super) fn paint_level(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) {
        let l = &self.layout;
        let measure = self.measure;
        let (label, _) = styles(self.dpi);
        let percent = self.state.percent();
        // The level, right-aligned in its box.
        let text = format!("{percent}%");
        let (tw, th) = measure(&text, &label);
        let pr = l.percent;
        put_text(
            win,
            TEXT_PERCENT,
            &text,
            label,
            [
                origin[0] + (pr.x + pr.w - tw) as f32,
                origin[1] + pr.y as f32 + (pr.h - th) as f32 / 2.0,
            ],
            pal.dim,
        );
    }

    /// The separators and the header.
    pub(super) fn paint_separators(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) {
        let dpi = self.dpi;
        let l = &self.layout;
        let measure = self.measure;
        let (_, header) = styles(dpi);
        let inset = px(style::ROW_PAD_X, dpi) as f32;
        // The separators, the header and the devices.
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
        put_text(
            win,
            TEXT_HEADER,
            HEADER,
            header,
            row_at(origin, inset, l.header, measure("0", &header).1, 0.0),
            pal.dim,
        );
    }

    /// One row per output device, the check mark on the default one.
    pub(super) fn paint_devices(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) {
        let dpi = self.dpi;
        let l = &self.layout;
        let measure = self.measure;
        let (label, _) = styles(dpi);
        let inset = px(style::ROW_PAD_X, dpi) as f32;
        let room = (l.w - 2 * (px(style::PAD, dpi) + px(style::ROW_PAD_X, dpi))).max(1) as u32;
        let lead = (px(style::ICON, dpi) + px(style::ICON_GAP, dpi)) as f32;
        let text_room = room.saturating_sub(lead as u32).max(1);
        let rows = &l.devices;
        for i in 0..MAX_DEVICES {
            let (text_slot, quad_slot) = (TEXT_DEVICE + i, QUAD_CHECK + i);
            let (Some(row), Some(device)) = (rows.get(i), self.state.devices.get(i)) else {
                win.clear_quad(quad_slot);
                if i == 0 && self.state.devices.is_empty() {
                    put_text(
                        win,
                        text_slot,
                        NO_DEVICE,
                        label,
                        row_at(origin, inset, rows[0], measure("0", &label).1, lead),
                        pal.dim,
                    );
                } else {
                    put_text(win, text_slot, "", label, [0.0; 2], pal.dim);
                }
                continue;
            };
            let name_style = label.with_max_width(text_room);
            put_text(
                win,
                text_slot,
                &device.name,
                name_style,
                row_at(origin, inset, *row, measure("0", &label).1, lead),
                pal.text,
            );
            if device.is_default {
                let side = px(style::ICON, dpi) as f32;
                let rect = RectF {
                    x: origin[0] + row.x as f32 + inset,
                    y: origin[1] + row.y as f32 + (row.h as f32 - side) / 2.0,
                    w: side,
                    h: side,
                };
                win.set_quad(
                    quad_slot,
                    solid(Z_ICON, rect, 0.0, pal.text, Some(IMAGE_CHECK)),
                );
            } else {
                win.clear_quad(quad_slot);
            }
        }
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
        let (label, _) = styles(dpi);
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
