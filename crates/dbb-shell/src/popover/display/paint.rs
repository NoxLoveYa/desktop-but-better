//! Drawing the display popover: the plate under the hovered row, the title, each display (name, HDR pill, slider or its
//! dim line, note), the separators, the mode rows and the settings row.

use dbb_glass::{Fill, RectF};

use super::super::{put_text, put_text_centred, IRect, Z_ICON, Z_MARK, Z_PLATE};
use super::layout::{thumb_size, thumb_x, title_room, DisplayBoxes, Target};
use super::model::{self, Pill, Row, Slider};
use super::{
    faded, px, style, DisplayPopover, GlassWindow, QuadSpec, GAP, IMAGE_CHECK, IMAGE_SUN,
    MAX_DISPLAYS, QUAD_CHECK, QUAD_DISPLAY, QUAD_FILL, QUAD_PILL, QUAD_PLATE, QUAD_SEP, QUAD_STRIDE,
    QUAD_SUN, QUAD_THUMB, QUAD_TRACK, SETTINGS_LABEL, THUMB, TEXT_DISPLAY, TEXT_INTRO, TEXT_LINE,
    TEXT_MAIN, TEXT_MODE, TEXT_MODE_HEADER, TEXT_MODE_LINE, TEXT_NAME, TEXT_NOTE, TEXT_PERCENT,
    TEXT_PILL, TEXT_SETTINGS, TEXT_STRIDE, TEXT_TITLE, TITLE,
};

/// Accent fill and the ink on it.
type Accent = ([f32; 4], [f32; 4]);

/// What the painters of a display share: the glass's origin in the window, the palette and the accent.
pub(super) struct Ink<'a> {
    pub origin: [f32; 2],
    pub pal: &'a style::Palette,
    pub accent: Accent,
}

/// Quad slots of display `i`, text slots of display `i`.
fn qslot(i: usize, k: usize) -> usize {
    QUAD_DISPLAY + i * QUAD_STRIDE + k
}

fn tslot(i: usize, k: usize) -> usize {
    TEXT_DISPLAY + i * TEXT_STRIDE + k
}

impl DisplayPopover {
    /// The plate under the hovered (or focused) mode or settings row, stronger while the button is down on it. Returns
    /// the target it is under.
    pub(super) fn paint_plate(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) -> Option<Target> {
        let plated = self
            .hover
            .or(self.focus)
            .filter(|t| matches!(t, Target::Mode(_) | Target::Settings));
        match plated {
            Some(t) => win.set_quad(
                QUAD_PLATE,
                solid(
                    Z_PLATE,
                    self.layout.rect(t).shifted(origin),
                    px(style::ROW_RADIUS, self.dpi) as f32,
                    pal.plate_of(self.pressed == Some(t)),
                    None,
                ),
            ),
            None => win.clear_quad(QUAD_PLATE),
        }
        plated
    }

    /// The title, and the line under it when there is nothing else to show.
    pub(super) fn paint_title(&self, win: &mut GlassWindow, origin: [f32; 2], pal: &style::Palette) {
        let s = style::styles(self.dpi);
        let inset = px(style::ROW_PAD_X, self.dpi) as f32;
        let measure = self.measure;
        let room = title_room(&self.layout, self.dpi) as u32;
        let t = self.layout.title;
        put_text(
            win,
            TEXT_TITLE,
            TITLE,
            s.header.with_max_width(room),
            row_at(origin, inset, t, measure("0", &s.header).1, 0.0),
            pal.text,
        );
        match (self.model.intro, self.layout.intro) {
            (Some(line), Some(r)) => put_text(
                win,
                TEXT_INTRO,
                line,
                s.label.with_max_width(self.line_room()),
                row_at(origin, inset, r, measure("0", &s.label).1, 0.0),
                pal.dim,
            ),
            _ => put_text(win, TEXT_INTRO, "", s.label, [0.0; 2], pal.dim),
        }
    }

    /// The width a dim line may take.
    fn line_room(&self) -> u32 {
        let dpi = self.dpi;
        (self.layout.w - 2 * (px(style::PAD, dpi) + px(style::ROW_PAD_X, dpi))).max(1) as u32
    }

    /// Display `i`: its name, pill, slider and note; its slots are cleared when the popover has fewer displays.
    pub(super) fn paint_display(
        &self,
        win: &mut GlassWindow,
        i: usize,
        ink: &Ink<'_>,
    ) {
        let (Some(row), Some(b)) = (self.model.displays.get(i), self.layout.displays.get(i)) else {
            self.clear_display(win, i);
            return;
        };
        let (origin, pal) = (ink.origin, ink.pal);
        self.paint_name(win, i, row, b, origin, pal);
        self.paint_pill(win, i, row, b, ink);
        self.paint_slider(win, i, row, b, ink);
        let s = style::styles(self.dpi);
        let inset = px(style::ROW_PAD_X, self.dpi) as f32;
        match (row.note, b.note) {
            (Some(note), Some(r)) => put_text(
                win,
                tslot(i, TEXT_NOTE),
                note,
                s.label.with_max_width(self.line_room()),
                row_at(origin, inset, r, (self.measure)("0", &s.label).1, 0.0),
                pal.dim,
            ),
            _ => put_text(win, tslot(i, TEXT_NOTE), "", s.label, [0.0; 2], pal.dim),
        }
    }

    fn clear_display(&self, win: &mut GlassWindow, i: usize) {
        let label = style::styles(self.dpi).label;
        for k in 0..TEXT_STRIDE {
            put_text(win, tslot(i, k), "", label, [0.0; 2], [0.0; 4]);
        }
        for k in 0..QUAD_STRIDE {
            win.clear_quad(qslot(i, k));
        }
    }

    /// The name and the dim "Main" after it, up to the pill.
    fn paint_name(
        &self,
        win: &mut GlassWindow,
        i: usize,
        row: &Row,
        b: &DisplayBoxes,
        origin: [f32; 2],
        pal: &style::Palette,
    ) {
        let s = style::styles(self.dpi);
        let measure = self.measure;
        let (inset, gap) = (px(style::ROW_PAD_X, self.dpi), px(GAP, self.dpi));
        let end = b.pill.map_or(b.name.x + b.name.w - inset, |p| p.x - gap);
        let main_w = if row.main {
            gap + measure(model::MAIN_LABEL, &s.hint).0
        } else {
            0
        };
        let room = (end - (b.name.x + inset) - main_w).max(1);
        let name_w = measure(&row.name, &s.label).0.min(room);
        put_text(
            win,
            tslot(i, TEXT_NAME),
            &row.name,
            s.label.with_max_width(room as u32),
            row_at(origin, inset as f32, b.name, measure("0", &s.label).1, 0.0),
            pal.text,
        );
        let main = if row.main { model::MAIN_LABEL } else { "" };
        put_text(
            win,
            tslot(i, TEXT_MAIN),
            main,
            s.hint,
            row_at(
                origin,
                inset as f32,
                b.name,
                measure("0", &s.hint).1,
                (name_w + gap) as f32,
            ),
            pal.dim,
        );
    }

    /// The HDR pill: accent with white text when on, a faint plate when off, dimmed while switching and when limited.
    fn paint_pill(&self, win: &mut GlassWindow, i: usize, row: &Row, b: &DisplayBoxes, ink: &Ink<'_>) {
        let Ink { origin, pal, accent: (accent, on_accent) } = *ink;
        let (Some(pill), Some(rect)) = (row.pill, b.pill) else {
            win.clear_quad(qslot(i, QUAD_PILL));
            put_text(
                win,
                tslot(i, TEXT_PILL),
                "",
                style::styles(self.dpi).hint,
                [0.0; 2],
                pal.dim,
            );
            return;
        };
        let lit = self.hover == Some(Target::Pill(i)) || self.focus == Some(Target::Pill(i));
        let down = self.pressed == Some(Target::Pill(i));
        let (fill, ink) = pill_colours(pill, lit, down, pal, accent, on_accent);
        win.set_quad(
            qslot(i, QUAD_PILL),
            solid(Z_MARK, rect.shifted(origin), rect.h as f32 / 2.0, fill, None),
        );
        let hint = style::styles(self.dpi).hint;
        let size = (self.measure)(model::HDR_LABEL, &hint);
        let [cx, cy] = rect.centre();
        put_text_centred(
            win,
            tslot(i, TEXT_PILL),
            model::HDR_LABEL,
            hint,
            size,
            [origin[0] + cx, origin[1] + cy],
            ink,
        );
    }

    /// The slider row: the sun, the track, the thumb and the level, or the dim line in their place.
    fn paint_slider(&self, win: &mut GlassWindow, i: usize, row: &Row, b: &DisplayBoxes, ink: &Ink<'_>) {
        let Ink { origin, pal, accent: (accent, _) } = *ink;
        let s = style::styles(self.dpi);
        let measure = self.measure;
        let inset = px(style::ROW_PAD_X, self.dpi) as f32;
        let Some(percent) = row.slider.percent() else {
            for k in [QUAD_TRACK, QUAD_FILL, QUAD_THUMB, QUAD_SUN] {
                win.clear_quad(qslot(i, k));
            }
            put_text(win, tslot(i, TEXT_PERCENT), "", s.label, [0.0; 2], pal.dim);
            put_text(
                win,
                tslot(i, TEXT_LINE),
                model::UNSUPPORTED_LINE,
                s.label.with_max_width(self.line_room()),
                row_at(origin, inset, b.row, measure("0", &s.label).1, 0.0),
                pal.dim,
            );
            return;
        };
        put_text(win, tslot(i, TEXT_LINE), "", s.label, [0.0; 2], pal.dim);
        let busy = matches!(row.slider, Slider::Busy { .. });
        let dim = if busy { 0.45 } else { 1.0 };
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
        let text = match row.slider {
            Slider::Busy { label, .. } => label.to_string(),
            _ => format!("{percent}%"),
        };
        let (tw, th) = measure(&text, &s.label);
        let pr = b.percent;
        put_text(
            win,
            tslot(i, TEXT_PERCENT),
            &text,
            s.label,
            [
                origin[0] + (pr.x + pr.w - tw) as f32,
                origin[1] + pr.y as f32 + (pr.h - th) as f32 / 2.0,
            ],
            pal.dim,
        );
    }

    /// The separators; the slots past the last one are cleared.
    pub(super) fn paint_separators(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) {
        let inset = px(style::ROW_PAD_X, self.dpi);
        let thick = px(1, self.dpi).max(1);
        for k in 0..=MAX_DISPLAYS + 1 {
            match self.layout.separators.get(k) {
                Some(sep) => {
                    let line = IRect {
                        x: sep.x + inset,
                        y: sep.y + sep.h / 2,
                        w: sep.w - 2 * inset,
                        h: thick,
                    };
                    win.set_quad(
                        QUAD_SEP + k,
                        solid(Z_MARK, line.shifted(origin), 0.0, pal.separator, None),
                    );
                }
                None => win.clear_quad(QUAD_SEP + k),
            }
        }
    }

    /// The "Mode" header, the four radio rows with the check on the current one, and the line under them.
    pub(super) fn paint_modes(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
        plated: Option<Target>,
    ) {
        let s = style::styles(self.dpi);
        let measure = self.measure;
        let inset = px(style::ROW_PAD_X, self.dpi) as f32;
        let lead = (px(style::ICON, self.dpi) + px(style::ICON_GAP, self.dpi)) as f32;
        let room = self.line_room().saturating_sub(lead as u32).max(1);
        let header = self.layout.mode_header.map_or("", |_| model::MODE_HEADER);
        let header_at = self.layout.mode_header.unwrap_or_default();
        put_text(
            win,
            TEXT_MODE_HEADER,
            header,
            s.header,
            row_at(origin, inset, header_at, measure("0", &s.header).1, 0.0),
            pal.dim,
        );
        for k in 0..4 {
            let (Some(row), Some(r)) = (self.model.modes.get(k), self.layout.modes.get(k)) else {
                win.clear_quad(QUAD_CHECK + k);
                put_text(win, TEXT_MODE + k, "", s.label, [0.0; 2], pal.dim);
                continue;
            };
            let ink = if !row.enabled && !row.current {
                pal.disabled
            } else if plated == Some(Target::Mode(k)) {
                pal.plate_text
            } else {
                pal.text
            };
            put_text(
                win,
                TEXT_MODE + k,
                row.label,
                s.label.with_max_width(room),
                row_at(origin, inset, *r, measure("0", &s.label).1, lead),
                ink,
            );
            if row.current {
                let side = px(style::ICON, self.dpi) as f32;
                let rect = RectF {
                    x: origin[0] + r.x as f32 + inset,
                    y: origin[1] + r.y as f32 + (r.h as f32 - side) / 2.0,
                    w: side,
                    h: side,
                };
                win.set_quad(
                    QUAD_CHECK + k,
                    solid(Z_ICON, rect, 0.0, ink, Some(IMAGE_CHECK)),
                );
            } else {
                win.clear_quad(QUAD_CHECK + k);
            }
        }
        match (&self.model.mode_line, self.layout.mode_line) {
            (Some(line), Some(r)) => put_text(
                win,
                TEXT_MODE_LINE,
                line,
                s.label.with_max_width(self.line_room()),
                row_at(origin, inset, r, measure("0", &s.label).1, 0.0),
                pal.dim,
            ),
            _ => put_text(win, TEXT_MODE_LINE, "", s.label, [0.0; 2], pal.dim),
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
        let label = style::styles(self.dpi).label;
        let ink = if plated == Some(Target::Settings) {
            pal.plate_text
        } else {
            pal.text
        };
        put_text(
            win,
            TEXT_SETTINGS,
            SETTINGS_LABEL,
            label.with_max_width(self.line_room()),
            row_at(
                origin,
                px(style::ROW_PAD_X, self.dpi) as f32,
                self.layout.settings,
                (self.measure)("0", &label).1,
                0.0,
            ),
            ink,
        );
    }
}

/// The fill and the ink of the pill: accent and its ink when on, a faint plate and the text colour when off (the quads
/// have no outline), dimmed while switching and when limited, a little stronger under the pointer.
fn pill_colours(
    pill: Pill,
    lit: bool,
    down: bool,
    pal: &style::Palette,
    accent: [f32; 4],
    on_accent: [f32; 4],
) -> ([f32; 4], [f32; 4]) {
    let boost = if down {
        0.28
    } else if lit {
        0.2
    } else {
        0.12
    };
    let on = |on: bool| {
        if on {
            (accent, on_accent)
        } else {
            (faded(pal.text, boost), pal.text)
        }
    };
    match pill {
        Pill::On => on(true),
        Pill::Off => on(false),
        Pill::Switching { on: target } => {
            let (fill, ink) = on(target);
            (faded(fill, 0.5), faded(ink, 0.6))
        }
        Pill::Limited => (faded(pal.text, 0.08), pal.disabled),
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
