//! The brightness row of a display: the sun, the track with its fill and thumb, and the level, or the dim line in their
//! place when the monitor has no brightness control.

use dbb_glass::RectF;

use super::super::layout::{thumb_size, thumb_x, DisplayBoxes, Target};
use super::super::model::{self, Row, Slider};
use super::super::{
    faded, px, style, Display, GlassWindow, IMAGE_SUN, QUAD_FILL, QUAD_SUN, QUAD_THUMB, QUAD_TRACK,
    TEXT_LINE, TEXT_PERCENT, THUMB,
};
use super::{qslot, row_at, solid, tslot, Ink};
use crate::popover::{put_text, Z_ICON, Z_MARK};

impl Display {
    /// The slider row: the sun, the track, the thumb and the level, or the dim line in their place.
    pub(super) fn paint_slider(
        &self,
        win: &mut GlassWindow,
        i: usize,
        row: &Row,
        b: &DisplayBoxes,
        ink: &Ink<'_>,
    ) {
        let label = style::styles(self.dpi).label;
        let Some(percent) = row.slider.percent() else {
            for k in [QUAD_TRACK, QUAD_FILL, QUAD_THUMB, QUAD_SUN] {
                win.clear_quad(qslot(i, k));
            }
            put_text(
                win,
                tslot(i, TEXT_PERCENT),
                "",
                label,
                [0.0; 2],
                ink.pal.dim,
            );
            let inset = px(style::ROW_PAD_X, self.dpi) as f32;
            put_text(
                win,
                tslot(i, TEXT_LINE),
                model::UNSUPPORTED_LINE,
                label.with_max_width(self.line_room()),
                row_at(ink.origin, inset, b.row, (self.measure)("0", &label).1, 0.0),
                ink.pal.dim,
            );
            return;
        };
        put_text(win, tslot(i, TEXT_LINE), "", label, [0.0; 2], ink.pal.dim);
        // A slider that cannot move is dimmed.
        let dim = if matches!(row.slider, Slider::Busy { .. }) {
            0.45
        } else {
            1.0
        };
        self.paint_track(win, i, (percent, dim), b, ink);
        self.paint_level(win, i, row, b, ink);
    }

    /// The sun, the track, its filled part and the thumb (`level`: the percent and how much the row is dimmed).
    fn paint_track(
        &self,
        win: &mut GlassWindow,
        i: usize,
        (percent, dim): (u8, f32),
        b: &DisplayBoxes,
        ink: &Ink<'_>,
    ) {
        let (origin, pal, accent) = (ink.origin, ink.pal, ink.accent.0);
        win.set_quad(
            qslot(i, QUAD_SUN),
            solid(
                Z_ICON,
                b.sun.shifted(origin),
                0.0,
                faded(pal.dim, dim),
                Some(IMAGE_SUN),
            ),
        );
        let t = b.track;
        win.set_quad(
            qslot(i, QUAD_TRACK),
            solid(
                Z_MARK,
                t.shifted(origin),
                t.h as f32 / 2.0,
                faded(pal.text, 0.22 * dim),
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
                qslot(i, QUAD_FILL),
                solid(Z_MARK + 1, fill, t.h as f32 / 2.0, faded(accent, dim), None),
            );
        } else {
            win.clear_quad(qslot(i, QUAD_FILL));
        }
        let held = self.dragging == Some(i);
        let raised = self.hover == Some(Target::Slider(i)) || held;
        let thumb = thumb_size(px(THUMB, self.dpi), raised) as f32;
        let ty = t.y as f32 + t.h as f32 / 2.0;
        let ring = self.focus == Some(Target::Slider(i)) || held;
        let thumb_rect = RectF {
            x: origin[0] + cx - thumb / 2.0,
            y: origin[1] + ty - thumb / 2.0,
            w: thumb,
            h: thumb,
        };
        win.set_quad(
            qslot(i, QUAD_THUMB),
            solid(
                Z_ICON,
                thumb_rect,
                thumb / 2.0,
                faded(if ring { accent } else { pal.text }, dim),
                None,
            ),
        );
    }

    /// The level (or "Checking…", "No answer"), right-aligned in its box.
    fn paint_level(
        &self,
        win: &mut GlassWindow,
        i: usize,
        row: &Row,
        b: &DisplayBoxes,
        ink: &Ink<'_>,
    ) {
        let label = style::styles(self.dpi).label;
        let text = match row.slider {
            Slider::Busy { label, .. } => label.to_string(),
            Slider::Level(p) => format!("{p}%"),
            Slider::Unsupported => String::new(),
        };
        let (tw, th) = (self.measure)(&text, &label);
        let pr = b.percent;
        put_text(
            win,
            tslot(i, TEXT_PERCENT),
            &text,
            label,
            [
                ink.origin[0] + (pr.x + pr.w - tw) as f32,
                ink.origin[1] + pr.y as f32 + (pr.h - th) as f32 / 2.0,
            ],
            ink.pal.dim,
        );
    }
}
