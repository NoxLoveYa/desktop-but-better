//! Drawing the keyboard popover: the title, the input methods with the check on the current one, and the two link rows.

use dbb_glass::{Fill, RectF};
use dbb_win::{keyboard::Entry, text::TextStyle};

use super::super::{pin_room, put_text, IRect, Z_ICON, Z_MARK, Z_PLATE};
use super::layout::{split, MAX_ROWS};
use super::{
    px, style, GlassWindow, Keyboard, QuadSpec, Target, IMAGE_CHECK, MORE_LABEL, QUAD_CHECK,
    QUAD_PLATE, QUAD_SEP, SETTINGS_LABEL, TEXT_CODE, TEXT_LANG, TEXT_MORE, TEXT_NAME,
    TEXT_SETTINGS, TEXT_TITLE, TITLE,
};

/// How much of the ink the layout name keeps (`docs/status-items-extra.md` 4.9: dimmed to 70 %).
const NAME_ALPHA: f32 = 0.7;

impl Keyboard {
    /// The plate under the hovered (or focused) control. Returns that control.
    pub(super) fn paint_plate(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) -> Option<Target> {
        let plated = self.hover.or(self.focus);
        match plated {
            Some(t) => {
                let down = self.pressed == Some(t);
                win.set_quad(
                    QUAD_PLATE,
                    solid(
                        Z_PLATE,
                        self.layout.rect(t).shifted(origin),
                        px(style::ROW_RADIUS, self.dpi) as f32,
                        pal.plate_of(down),
                        None,
                    ),
                );
            }
            None => win.clear_quad(QUAD_PLATE),
        }
        plated
    }

    /// The title row's text (the pin button is the wrapper's).
    pub(super) fn paint_title(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) {
        let label = style::styles(self.dpi).label;
        let room = (self.layout.title.w - 2 * px(style::ROW_PAD_X, self.dpi) - pin_room(self.dpi))
            .max(1) as u32;
        put_text(
            win,
            TEXT_TITLE,
            TITLE,
            label.with_max_width(room),
            self.row_origin(origin, self.layout.title, &label, self.inset()),
            pal.text,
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

    /// One row per listed input method; the slots of the rows that are not there are cleared.
    pub(super) fn paint_entries(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
        plated: Option<Target>,
    ) {
        self.paint_check(win, origin, pal);
        for i in 0..MAX_ROWS {
            match (self.layout.rows.get(i), self.state.entries.get(i)) {
                (Some(row), Some(entry)) => {
                    let ink = if plated == Some(Target::Entry(i)) {
                        pal.plate_text
                    } else {
                        pal.text
                    };
                    self.paint_entry(win, origin, i, (*row, entry), ink);
                }
                _ => self.clear_entry(win, i),
            }
        }
    }

    /// The check mark in the current input method's row, none when no listed one is current.
    fn paint_check(&self, win: &mut GlassWindow, origin: [f32; 2], pal: &style::Palette) {
        let Some(row) = self.current.and_then(|i| self.layout.rows.get(i)) else {
            win.clear_quad(QUAD_CHECK);
            return;
        };
        let side = px(style::ICON, self.dpi) as f32;
        let rect = RectF {
            x: origin[0] + (row.x + self.layout.columns.check) as f32,
            y: origin[1] + row.y as f32 + (row.h as f32 - side) / 2.0,
            w: side,
            h: side,
        };
        win.set_quad(
            QUAD_CHECK,
            solid(Z_ICON, rect, 0.0, pal.text, Some(IMAGE_CHECK)),
        );
    }

    fn clear_entry(&self, win: &mut GlassWindow, i: usize) {
        let label = style::styles(self.dpi).label;
        for slot in [TEXT_CODE + i, TEXT_LANG + i, TEXT_NAME + i] {
            put_text(win, slot, "", label, [0.0; 2], [0.0; 4]);
        }
    }

    /// The code (semibold, in its column), the language name and the layout name, dimmed, after it on the same line.
    fn paint_entry(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        i: usize,
        (row, entry): (IRect, &Entry),
        ink: [f32; 4],
    ) {
        let (dpi, measure) = (self.dpi, self.measure);
        let label = style::styles(dpi).label;
        let bold = TextStyle::semibold(label.px);
        let c = self.layout.columns;
        let inset = px(style::ROW_PAD_X, dpi);
        put_text(
            win,
            TEXT_CODE + i,
            &entry.code,
            bold.with_max_width(c.code_w.max(1) as u32),
            self.row_origin(origin, row, &bold, c.code),
            ink,
        );
        let room = row.w - inset - c.text;
        let gap = px(style::ICON_GAP, dpi);
        let (lang_w, name_w) = (
            measure(&entry.language, &label).0,
            measure(&entry.name, &label).0,
        );
        let (lang_room, name_room) = split(room, lang_w, name_w, gap);
        put_text(
            win,
            TEXT_LANG + i,
            &entry.language,
            label.with_max_width(lang_room.max(1) as u32),
            self.row_origin(origin, row, &label, c.text),
            ink,
        );
        let shown = lang_w.min(lang_room);
        let name = if name_room > 0 { &entry.name } else { "" };
        put_text(
            win,
            TEXT_NAME + i,
            name,
            label.with_max_width(name_room.max(1) as u32),
            self.row_origin(origin, row, &label, c.text + shown + gap),
            style::faded(ink, NAME_ALPHA),
        );
    }

    /// "More in Settings…" and "Keyboard settings…".
    pub(super) fn paint_links(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
        plated: Option<Target>,
    ) {
        let label = style::styles(self.dpi).label;
        let room = (self.layout.w - 2 * (px(style::PAD, self.dpi) + px(style::ROW_PAD_X, self.dpi)))
            .max(1) as u32;
        let ink = |t: Target| {
            if plated == Some(t) {
                pal.plate_text
            } else {
                pal.text
            }
        };
        match self.layout.more {
            Some(row) => put_text(
                win,
                TEXT_MORE,
                MORE_LABEL,
                label.with_max_width(room),
                self.row_origin(origin, row, &label, self.inset()),
                ink(Target::More),
            ),
            None => put_text(win, TEXT_MORE, "", label, [0.0; 2], [0.0; 4]),
        }
        put_text(
            win,
            TEXT_SETTINGS,
            SETTINGS_LABEL,
            label.with_max_width(room),
            self.row_origin(origin, self.layout.settings, &label, self.inset()),
            ink(Target::Settings),
        );
    }

    /// The top-left corner of a text in `row`, `dx` right of the row's left edge, centred on the row's height.
    fn row_origin(&self, origin: [f32; 2], row: IRect, style: &TextStyle, dx: i32) -> [f32; 2] {
        let h = (self.measure)("0", style).1;
        [
            origin[0] + (row.x + dx) as f32,
            origin[1] + row.y as f32 + (row.h - h) as f32 / 2.0,
        ]
    }

    /// Where the text of a title or a link row starts, right of the row's left edge.
    fn inset(&self) -> i32 {
        px(style::ROW_PAD_X, self.dpi)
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
