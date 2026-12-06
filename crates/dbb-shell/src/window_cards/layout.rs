//! The geometry of a set of window cards (docs/window-switching.md 2.4 and 3.4), pure.
//!
//! Every size is a design number at 100 % (the specs below) turned into device pixels with `style::px(v, dpi)`, so at
//! 144 dpi each size is 1.5 times the one at 96 dpi (to the nearest pixel). All rectangles are relative to the panel's
//! top-left corner; the caller places the panel on the screen.
//!
//! * [`Mode::Row`] (the dock's window list): one row of cards. When the row does not fit, the thumbnail box shrinks in
//!   steps of 8 px to 140 x 88; if it still does not, **list mode**: rows of 32 with no thumbnails, at most 12 visible.
//! * [`Mode::Grid`] (the switcher): as many columns as fit; the box shrinks in steps of 8 px to 160 x 100 until every
//!   card fits; then the view scrolls by whole rows.
//!
//! Never more than [`MAX_VISIBLE`] cards are visible at once, so never more than that many thumbnails are registered.

use dbb_win::backdrop::Rect;

use crate::menu::style::{self, px};
use crate::popover::IRect;

/// The most cards visible at once (and so the most thumbnails registered): the bound of the DWM composition cost.
pub const MAX_VISIBLE: usize = 40;
/// The most rows of the list mode that are visible.
pub const LIST_MAX_ROWS: usize = 12;

/// Which of the two card layouts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// One row of cards (the dock's window list).
    Row,
    /// Rows and columns, scrolling by whole rows (the Alt+Tab switcher).
    Grid,
}

/// The room the panel may take (device pixels).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_w: i32,
    pub max_h: i32,
}

impl Limits {
    /// The dock list: the work area's width and height less 16 px (design) on each side.
    pub fn row(work: Rect, dpi: u32) -> Self {
        let margin = 2 * px(16, dpi);
        Self {
            max_w: (work.width() - margin).max(1),
            max_h: (work.height() - margin).max(1),
        }
    }

    /// The switcher: at most 92 % of the work area's width and 80 % of its height.
    pub fn grid(work: Rect) -> Self {
        Self {
            max_w: (work.width() * 92 / 100).max(1),
            max_h: (work.height() * 80 / 100).max(1),
        }
    }
}

/// The design numbers of one mode (px at 100 %).
struct Spec {
    panel_pad: i32,
    panel_radius: i32,
    card_pad: i32,
    card_radius: i32,
    header: i32,
    icon: i32,
    icon_gap: i32,
    close: i32,
    /// Between the header and the thumbnail box.
    head_gap: i32,
    /// Between two cards.
    gap: i32,
    /// The thumbnail box's width at the start and at the end of the shrinking (the height follows, 16:10).
    box_start: i32,
    box_min: i32,
    /// The app icon drawn in the box of a card without a live thumbnail.
    big_icon: i32,
    title_px: i32,
}

const ROW: Spec = Spec {
    panel_pad: 10,
    panel_radius: style::RADIUS,
    card_pad: 8,
    card_radius: 10,
    header: 24,
    icon: 16,
    icon_gap: 8,
    close: 16,
    head_gap: 6,
    gap: 8,
    box_start: 200,
    box_min: 140,
    big_icon: 48,
    title_px: 12,
};

const GRID: Spec = Spec {
    panel_pad: 18,
    panel_radius: 24,
    card_pad: 10,
    card_radius: 14,
    header: 28,
    icon: 20,
    icon_gap: 8,
    close: 20,
    head_gap: 8,
    gap: 12,
    box_start: 256,
    box_min: 160,
    big_icon: 64,
    title_px: 13,
};

/// List mode (the row mode's fallback): the row, its width, its inner padding.
const LIST_ROW: i32 = 32;
const LIST_WIDTH: i32 = 320;
const LIST_PAD: i32 = 8;
const LIST_RADIUS: i32 = 8;
/// The thumbnail box shrinks by this much (design px, width) per step.
const SHRINK_STEP: i32 = 8;

/// The thumbnail box's height for width `w` at 16:10, to the nearest pixel (200 gives 125, 140 gives 88).
fn box_height(w: i32) -> i32 {
    (w * 10 + 8) / 16
}

/// The box widths tried, largest first, ending with the minimum.
fn box_widths(spec: &Spec) -> Vec<i32> {
    let mut out = vec![spec.box_start];
    while let Some(&last) = out.last() {
        if last <= spec.box_min {
            break;
        }
        out.push((last - SHRINK_STEP).max(spec.box_min));
    }
    out
}

/// The rectangles of one card, relative to the panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CardRects {
    /// The whole card (the plate, the hit area).
    pub card: IRect,
    /// The top strip: icon, title and close glyph.
    pub header: IRect,
    pub icon: IRect,
    /// The room of the title (it never runs under the close glyph).
    pub title: IRect,
    pub close: IRect,
    /// Where the thumbnail goes; empty in list mode.
    pub thumb_box: IRect,
}

/// Device sizes the painter needs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sizes {
    pub icon_px: u32,
    /// The app icon of a card without a live thumbnail (0 in list mode: there is no box).
    pub big_icon_px: u32,
    pub close_px: u32,
    pub title_px: u32,
    pub card_radius: i32,
    pub panel_radius: i32,
    pub panel_pad: i32,
}

/// Where the cards of a set are. Built by [`layout`]; [`CardsLayout::set_first_row`] scrolls it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardsLayout {
    pub mode: Mode,
    /// Row mode did not fit: rows without thumbnails.
    pub list_mode: bool,
    pub dpi: u32,
    /// How many cards there are in all.
    pub count: usize,
    /// The panel at (0, 0).
    pub panel: IRect,
    pub cols: usize,
    /// All rows, and how many are visible at once (equal unless the view scrolls).
    pub rows: usize,
    pub visible_rows: usize,
    pub first_row: usize,
    /// The thumbnail box in device pixels (0 x 0 in list mode).
    pub box_size: (i32, i32),
    pub sizes: Sizes,
    /// The visible cards in reading order; card `first_index() + k` is `cards[k]`.
    pub cards: Vec<CardRects>,
    /// What [`CardsLayout::set_first_row`] needs to place the cards again.
    frame: Frame,
}

/// The device metrics the card rectangles are made from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame {
    card: (i32, i32),
    gap: i32,
    pad: i32,
    card_pad: i32,
    header: i32,
    icon: i32,
    icon_gap: i32,
    close: i32,
    head_gap: i32,
    box_size: (i32, i32),
    list: bool,
}

impl CardsLayout {
    /// The index of the first visible card.
    pub fn first_index(&self) -> usize {
        self.first_row * self.cols
    }

    /// The indices of the visible cards.
    pub fn visible(&self) -> std::ops::Range<usize> {
        let first = self.first_index().min(self.count);
        first..(first + self.cards.len()).min(self.count)
    }

    /// The rectangles of card `index`, when it is visible.
    pub fn rects(&self, index: usize) -> Option<&CardRects> {
        self.cards.get(index.checked_sub(self.first_index())?)
    }

    /// The row card `index` is in.
    pub fn row_of(&self, index: usize) -> usize {
        index / self.cols.max(1)
    }

    /// The greatest value of `first_row`.
    pub fn max_first_row(&self) -> usize {
        self.rows.saturating_sub(self.visible_rows)
    }

    /// Scrolls to `row` (clamped to the rows that exist). Returns whether the view moved.
    pub fn set_first_row(&mut self, row: usize) -> bool {
        let row = row.min(self.max_first_row());
        if row == self.first_row {
            return false;
        }
        self.first_row = row;
        self.cards = place_cards(&self.frame, self.cols, self.count, row, self.visible_rows);
        true
    }
}

/// The layout of `count` cards: the mode's own rules, within `limits`, at `dpi`.
pub fn layout(count: usize, mode: Mode, limits: Limits, dpi: u32) -> CardsLayout {
    let spec = match mode {
        Mode::Row => &ROW,
        Mode::Grid => &GRID,
    };
    let widths = box_widths(spec);
    let sized = |w: i32| frame_of(spec, w, dpi);
    match mode {
        Mode::Row => {
            let fit = widths
                .iter()
                .map(|&w| sized(w))
                .find(|f| row_fits(f, count, limits));
            match fit {
                Some(f) => grid_layout(mode, f, spec, count, limits, dpi),
                None => list_layout(spec, count, limits, dpi),
            }
        }
        Mode::Grid => {
            let frames: Vec<Frame> = widths.iter().map(|&w| sized(w)).collect();
            let fit = frames.iter().find(|f| grid_fits(f, count, limits));
            let f = *fit.unwrap_or_else(|| frames.last().expect("at least one size"));
            grid_layout(mode, f, spec, count, limits, dpi)
        }
    }
}

fn frame_of(spec: &Spec, box_w: i32, dpi: u32) -> Frame {
    let box_size = (px(box_w, dpi), px(box_height(box_w), dpi));
    let (pad, header, head_gap) = (
        px(spec.card_pad, dpi),
        px(spec.header, dpi),
        px(spec.head_gap, dpi),
    );
    Frame {
        card: (
            2 * pad + box_size.0,
            2 * pad + header + head_gap + box_size.1,
        ),
        gap: px(spec.gap, dpi),
        pad: px(spec.panel_pad, dpi),
        card_pad: pad,
        header,
        icon: px(spec.icon, dpi),
        icon_gap: px(spec.icon_gap, dpi),
        close: px(spec.close, dpi),
        head_gap,
        box_size,
        list: false,
    }
}

/// Columns that fit the width (at least one), and how many rows that many columns take for `count` cards.
fn columns(f: &Frame, count: usize, max_w: i32) -> (usize, usize) {
    let room = max_w - 2 * f.pad + f.gap;
    let cols = (room / (f.card.0 + f.gap)).max(1) as usize;
    let cols = cols.min(count.max(1));
    (cols, count.div_ceil(cols).max(1))
}

/// How many rows fit the height, at least one, and never so many that more than [`MAX_VISIBLE`] cards show.
fn rows_that_fit(f: &Frame, count: usize, cols: usize, max_h: i32) -> usize {
    let room = max_h - 2 * f.pad + f.gap;
    let by_height = (room / (f.card.1 + f.gap)).max(1) as usize;
    if count <= MAX_VISIBLE {
        by_height
    } else {
        by_height.min((MAX_VISIBLE / cols).max(1))
    }
}

fn row_fits(f: &Frame, count: usize, limits: Limits) -> bool {
    let width = 2 * f.pad + count as i32 * f.card.0 + (count as i32 - 1).max(0) * f.gap;
    count <= MAX_VISIBLE && width <= limits.max_w && 2 * f.pad + f.card.1 <= limits.max_h
}

fn grid_fits(f: &Frame, count: usize, limits: Limits) -> bool {
    let (cols, rows) = columns(f, count, limits.max_w);
    rows <= rows_that_fit(f, count, cols, limits.max_h)
}

/// The cards of a row mode that fits and of a grid: columns by rows, scrolling when the rows do not all fit.
fn grid_layout(
    mode: Mode,
    f: Frame,
    spec: &Spec,
    count: usize,
    limits: Limits,
    dpi: u32,
) -> CardsLayout {
    let (cols, rows) = match mode {
        Mode::Row => (count.max(1), 1),
        Mode::Grid => columns(&f, count, limits.max_w),
    };
    let visible_rows = rows.min(rows_that_fit(&f, count, cols, limits.max_h));
    let (w, h) = (
        2 * f.pad + cols as i32 * f.card.0 + (cols as i32 - 1) * f.gap,
        2 * f.pad + visible_rows as i32 * f.card.1 + (visible_rows as i32 - 1) * f.gap,
    );
    CardsLayout {
        mode,
        list_mode: false,
        dpi,
        count,
        panel: IRect { x: 0, y: 0, w, h },
        cols,
        rows,
        visible_rows,
        first_row: 0,
        box_size: f.box_size,
        sizes: Sizes {
            icon_px: f.icon as u32,
            big_icon_px: px(spec.big_icon, dpi) as u32,
            close_px: f.close as u32,
            title_px: px(spec.title_px, dpi).max(1) as u32,
            card_radius: px(spec.card_radius, dpi),
            panel_radius: px(spec.panel_radius, dpi),
            panel_pad: f.pad,
        },
        cards: place_cards(&f, cols, count, 0, visible_rows),
        frame: f,
    }
}

/// List mode: rows of 32 under each other, 320 wide, at most 12 visible; no thumbnails.
fn list_layout(spec: &Spec, count: usize, limits: Limits, dpi: u32) -> CardsLayout {
    let pad = px(spec.panel_pad, dpi);
    let (row_h, side) = (px(LIST_ROW, dpi), px(LIST_PAD, dpi));
    let row_w = px(LIST_WIDTH, dpi).min(limits.max_w - 2 * pad).max(1);
    let by_height = ((limits.max_h - 2 * pad) / row_h).max(1) as usize;
    let visible_rows = count.clamp(1, LIST_MAX_ROWS).min(by_height);
    let f = Frame {
        card: (row_w, row_h),
        gap: 0,
        pad,
        card_pad: side,
        header: row_h,
        icon: px(ROW.icon, dpi),
        icon_gap: px(ROW.icon_gap, dpi),
        close: px(ROW.close, dpi),
        head_gap: 0,
        box_size: (0, 0),
        list: true,
    };
    CardsLayout {
        mode: Mode::Row,
        list_mode: true,
        dpi,
        count,
        panel: IRect {
            x: 0,
            y: 0,
            w: row_w + 2 * pad,
            h: visible_rows as i32 * row_h + 2 * pad,
        },
        cols: 1,
        rows: count.max(1),
        visible_rows,
        first_row: 0,
        box_size: (0, 0),
        sizes: Sizes {
            icon_px: f.icon as u32,
            big_icon_px: 0,
            close_px: f.close as u32,
            title_px: px(ROW.title_px, dpi).max(1) as u32,
            card_radius: px(LIST_RADIUS, dpi),
            panel_radius: px(spec.panel_radius, dpi),
            panel_pad: pad,
        },
        cards: place_cards(&f, 1, count, 0, visible_rows),
        frame: f,
    }
}

/// The rectangles of the visible cards: `visible_rows` rows from `first_row`, `cols` to a row.
fn place_cards(
    f: &Frame,
    cols: usize,
    count: usize,
    first_row: usize,
    visible_rows: usize,
) -> Vec<CardRects> {
    let first = first_row * cols;
    let last = (first + visible_rows * cols).min(count);
    (first..last)
        .map(|i| {
            let (row, col) = ((i / cols - first_row) as i32, (i % cols) as i32);
            let x = f.pad + col * (f.card.0 + f.gap);
            let y = f.pad + row * (f.card.1 + f.gap);
            card_rects(f, x, y)
        })
        .collect()
}

fn card_rects(f: &Frame, x: i32, y: i32) -> CardRects {
    let card = IRect {
        x,
        y,
        w: f.card.0,
        h: f.card.1,
    };
    let header = if f.list {
        card_inset(card, f.card_pad, 0, f.header)
    } else {
        card_inset(card, f.card_pad, f.card_pad, f.header)
    };
    let icon = IRect {
        x: header.x,
        y: header.y + (header.h - f.icon) / 2,
        w: f.icon,
        h: f.icon,
    };
    let close = IRect {
        x: header.x + header.w - f.close,
        y: header.y + (header.h - f.close) / 2,
        w: f.close,
        h: f.close,
    };
    let title_x = icon.x + icon.w + f.icon_gap;
    let title = IRect {
        x: title_x,
        y: header.y,
        w: (close.x - f.icon_gap - title_x).max(1),
        h: header.h,
    };
    let thumb_box = if f.list {
        IRect::default()
    } else {
        IRect {
            x: x + f.card_pad,
            y: header.y + header.h + f.head_gap,
            w: f.box_size.0,
            h: f.box_size.1,
        }
    };
    CardRects {
        card,
        header,
        icon,
        title,
        close,
        thumb_box,
    }
}

/// The header strip of `card`: `side` in from the left and right, `top` down, `h` high.
fn card_inset(card: IRect, side: i32, top: i32, h: i32) -> IRect {
    IRect {
        x: card.x + side,
        y: card.y + top,
        w: card.w - 2 * side,
        h,
    }
}

/// Where a source of `source` pixels goes inside `thumb_box`: its aspect kept, centred, never above 100 %.
pub fn fit_thumb(source: (i32, i32), thumb_box: IRect) -> IRect {
    let within = Rect {
        left: thumb_box.x,
        top: thumb_box.y,
        right: thumb_box.x + thumb_box.w,
        bottom: thumb_box.y + thumb_box.h,
    };
    let r = dbb_win::thumbnail::fit(source, within);
    IRect {
        x: r.left,
        y: r.top,
        w: r.width(),
        h: r.height(),
    }
}

#[cfg(test)]
mod tests;
