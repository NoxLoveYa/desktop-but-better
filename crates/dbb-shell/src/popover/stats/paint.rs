//! Drawing the stats popover: the title, a block per value (its name and reading, its graph on a faint track), the
//! separator and the Task Manager row.

use dbb_glass::{Fill, RectF};

use super::graph::{self, Row, DOWN, SLOTS, UP};
use super::layout::{Section, SectionBox};
use super::{
    px, style, GlassWindow, QuadSpec, Stats, QUAD_BARS, QUAD_PLATE, QUAD_SEP, QUAD_TRACK,
    TASK_LABEL, TEXT_SECTION, TEXT_TASK, TEXT_TITLE, TITLE, TRACK_RADIUS,
};
use crate::popover::{put_text, IRect, Z_MARK, Z_PLATE};

/// How much of the ink the bars take: the download and the faint upload.
const BAR_OPACITY: f32 = 0.6;
const UP_OPACITY: f32 = 0.3;

impl Stats {
    /// The plate under the Task Manager row while it is hovered or focused. Returns whether it is lit.
    pub(super) fn paint_plate(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) -> bool {
        let lit = self.hover || self.focus;
        if lit {
            let radius = px(style::ROW_RADIUS, self.dpi) as f32;
            let fill = pal.plate_of(self.pressed);
            let rect = self.layout.task.shifted(origin);
            win.set_quad(QUAD_PLATE, solid(Z_PLATE, rect, radius, fill, 1.0));
        } else {
            win.clear_quad(QUAD_PLATE);
        }
        lit
    }

    /// The title row's text (the pin button is the popover host's).
    pub(super) fn paint_title(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) {
        let header = style::styles(self.dpi).header;
        let inset = px(style::ROW_PAD_X, self.dpi) as f32;
        let at = self.text_top(self.layout.title, &header);
        put_text(
            win,
            TEXT_TITLE,
            TITLE,
            header,
            [
                origin[0] + self.layout.title.x as f32 + inset,
                origin[1] + at,
            ],
            pal.text,
        );
    }

    /// The blocks that are shown; the slots of the ones that are not are cleared.
    pub(super) fn paint_blocks(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) {
        for section in Section::ALL {
            let shown = self
                .layout
                .sections
                .iter()
                .zip(&self.rows)
                .find(|(b, _)| b.section == section);
            match shown {
                Some((block, row)) => self.paint_block(win, origin, pal, block, row),
                None => clear_block(win, section),
            }
        }
    }

    /// One block: the name on the left, the reading on the right, the adapter line, the track and the bars.
    fn paint_block(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
        block: &SectionBox,
        row: &Row,
    ) {
        let dpi = self.dpi;
        let styles = style::styles(dpi);
        let inset = px(style::ROW_PAD_X, dpi) as f32;
        let slot = TEXT_SECTION + 3 * block.section.index();
        let head = block.head;
        let top = origin[1] + self.text_top(head, &styles.label);
        put_text(
            win,
            slot,
            block.section.name(),
            styles.label,
            [origin[0] + head.x as f32 + inset, top],
            pal.text,
        );
        let value_w = (self.measure)(&row.value, &styles.label).0 as f32;
        put_text(
            win,
            slot + 1,
            &row.value,
            styles.label,
            [origin[0] + (head.x + head.w) as f32 - inset - value_w, top],
            pal.text,
        );
        match block.sub {
            Some(sub) => {
                let room = (sub.w - 2 * inset as i32).max(1) as u32;
                put_text(
                    win,
                    slot + 2,
                    &row.sub,
                    styles.hint.with_max_width(room),
                    [
                        origin[0] + sub.x as f32 + inset,
                        origin[1] + self.text_top(sub, &styles.hint),
                    ],
                    pal.dim,
                );
            }
            None => put_text(win, slot + 2, "", styles.hint, [0.0; 2], pal.dim),
        }
        self.paint_graph(win, origin, pal, block, row);
    }

    /// The track under a graph, and its bars: one quad per slot that has a value.
    fn paint_graph(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
        block: &SectionBox,
        row: &Row,
    ) {
        let i = block.section.index();
        let radius = px(TRACK_RADIUS, self.dpi) as f32;
        win.set_quad(
            QUAD_TRACK + i,
            solid(Z_PLATE, block.graph.shifted(origin), radius, pal.plate, 1.0),
        );
        for s in [DOWN, UP] {
            let boxes = match row.series.get(s) {
                Some(values) => graph::bars(block.graph, values, row.scale, self.dpi),
                None => Vec::new(),
            };
            let opacity = if s == UP { UP_OPACITY } else { BAR_OPACITY };
            for n in 0..SLOTS {
                let slot = bar_slot(i, s, n);
                match boxes.get(n).copied().flatten() {
                    Some(r) => win.set_quad(
                        slot,
                        solid(Z_MARK, r.shifted(origin), 0.0, pal.text, opacity),
                    ),
                    None => win.clear_quad(slot),
                }
            }
        }
    }

    /// The separator over the Task Manager row.
    pub(super) fn paint_separator(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) {
        let inset = px(style::ROW_PAD_X, self.dpi);
        let sep = self.layout.separator;
        let line = IRect {
            x: sep.x + inset,
            y: sep.y + sep.h / 2,
            w: sep.w - 2 * inset,
            h: px(1, self.dpi).max(1),
        };
        win.set_quad(
            QUAD_SEP,
            solid(Z_MARK, line.shifted(origin), 0.0, pal.separator, 1.0),
        );
    }

    /// The Task Manager row's text.
    pub(super) fn paint_task(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
        lit: bool,
    ) {
        let label = style::styles(self.dpi).label;
        let inset = px(style::ROW_PAD_X, self.dpi) as f32;
        let room = (self.layout.task.w - 2 * inset as i32).max(1) as u32;
        let ink = if lit { pal.plate_text } else { pal.text };
        put_text(
            win,
            TEXT_TASK,
            TASK_LABEL,
            label.with_max_width(room),
            [
                origin[0] + self.layout.task.x as f32 + inset,
                origin[1] + self.text_top(self.layout.task, &label),
            ],
            ink,
        );
    }

    /// The top of a line of `style` text centred in `row` (glass pixels).
    fn text_top(&self, row: IRect, style: &dbb_win::text::TextStyle) -> f32 {
        let height = (self.measure)("0", style).1;
        row.y as f32 + (row.h - height) as f32 / 2.0
    }
}

/// The quad slot of bar `n` of series `series` of the block of section number `section`.
pub(super) fn bar_slot(section: usize, series: usize, n: usize) -> usize {
    QUAD_BARS + (section * 2 + series) * SLOTS + n
}

/// Empties every slot of a block that is not shown.
fn clear_block(win: &mut GlassWindow, section: Section) {
    let i = section.index();
    let hint = style::styles(96).hint;
    for k in 0..3 {
        put_text(win, TEXT_SECTION + 3 * i + k, "", hint, [0.0; 2], [0.0; 4]);
    }
    win.clear_quad(QUAD_TRACK + i);
    for s in [DOWN, UP] {
        for n in 0..SLOTS {
            win.clear_quad(bar_slot(i, s, n));
        }
    }
}

/// A solid-filled quad.
fn solid(z: i32, rect: RectF, radius: f32, fill: [f32; 4], opacity: f32) -> QuadSpec {
    QuadSpec {
        z,
        rect,
        radius,
        fill: Fill::Solid(fill),
        image: None,
        opacity,
    }
}
