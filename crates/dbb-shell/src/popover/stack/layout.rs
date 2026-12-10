//! The boxes of the stack popover (`docs/dock-extras.md` 4.3): header, grid of cells, footer. Pure.

use super::super::IRect;
use crate::menu::style::{self, px};

/// Most items the grid ever shows (`dock.stack_items` goes up to 60).
pub const MAX_ITEMS: usize = 60;
/// Most columns of the grid.
pub const COLS_MAX: usize = 5;

// Sizes at 100 % scale, in device pixels [U: taste]; the glass, its radius, its film, the row height and the text sizes are
// the menus'.
/// One cell: the thumbnail and two lines of name under it.
const CELL_W: i32 = 88;
const CELL_H: i32 = 104;
/// The thumbnail's box and its distance from the cell's top.
pub const THUMB: i32 = 64;
const THUMB_TOP: i32 = 4;
/// Gap between the thumbnail and the name.
const NAME_GAP: i32 = 4;
/// The popover is never narrower than this (an empty folder, one item).
const MIN_W: i32 = 280;
/// The height of the one line of an empty or unavailable folder's body.
const BODY_H: i32 = 64;

/// How many columns `count` items fill: 0 for none, up to [`COLS_MAX`].
pub fn columns(count: usize) -> usize {
    count.min(COLS_MAX)
}

/// The widths (device pixels) the layout needs from the text of the footer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Footer {
    /// The link's text.
    pub link: i32,
    /// The "N more" text (0: none).
    pub more: i32,
}

/// What the pointer or a click is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Item(usize),
    /// The "Open in Explorer" link.
    Footer,
}

/// Where everything is, in glass pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    pub header: IRect,
    pub sep_top: IRect,
    /// One cell per item, row by row.
    pub cells: Vec<IRect>,
    pub cols: usize,
    pub rows: usize,
    /// The line of text of an empty or unavailable folder (no cells).
    pub body: IRect,
    pub sep_bottom: IRect,
    /// The footer row, its link on the left and the "more" text at the right end; empty without a footer.
    pub footer: IRect,
    pub link: IRect,
    pub more: IRect,
    pub has_footer: bool,
    dpi: u32,
}

impl Layout {
    /// `count` items (at most [`MAX_ITEMS`]); `footer`: the widths of the footer's texts, `None` for no footer.
    pub fn new(dpi: u32, count: usize, footer: Option<Footer>) -> Self {
        let count = count.min(MAX_ITEMS);
        let (pad, inset) = (px(style::PAD, dpi), px(style::ROW_PAD_X, dpi));
        let cols = columns(count);
        let rows = count.div_ceil(COLS_MAX);
        let (cell_w, cell_h) = (px(CELL_W, dpi), px(CELL_H, dpi));
        let grid_w = cols as i32 * cell_w;
        let f = footer.unwrap_or_default();
        let footer_w = if footer.is_some() {
            f.link + 2 * inset + px(style::HINT_GAP, dpi) + f.more
        } else {
            0
        };
        let w = px(MIN_W, dpi)
            .max(2 * pad + grid_w)
            .max(2 * pad + footer_w + inset);
        let row = |y: i32, h: i32| IRect {
            x: pad,
            y,
            w: w - 2 * pad,
            h,
        };
        let header = row(pad, px(style::ROW_H, dpi));
        let sep_top = row(header.y + header.h, px(style::SEPARATOR_H, dpi));
        let y0 = sep_top.y + sep_top.h;
        let x0 = pad + (w - 2 * pad - grid_w) / 2;
        let cells: Vec<IRect> = (0..count)
            .map(|i| IRect {
                x: x0 + (i % COLS_MAX) as i32 * cell_w,
                y: y0 + (i / COLS_MAX) as i32 * cell_h,
                w: cell_w,
                h: cell_h,
            })
            .collect();
        let body_h = if count == 0 { px(BODY_H, dpi) } else { 0 };
        let body = row(y0, body_h);
        let grid_bottom = y0 + rows as i32 * cell_h + body_h;
        let sep_bottom = row(
            grid_bottom,
            if footer.is_some() {
                px(style::SEPARATOR_H, dpi)
            } else {
                0
            },
        );
        let footer_row = row(
            sep_bottom.y + sep_bottom.h,
            if footer.is_some() {
                px(style::ROW_H, dpi)
            } else {
                0
            },
        );
        let link = IRect {
            w: (f.link + 2 * inset).min(footer_row.w),
            ..footer_row
        };
        let more = IRect {
            x: footer_row.x + footer_row.w - inset - f.more,
            w: f.more,
            ..footer_row
        };
        Self {
            w,
            h: footer_row.y + footer_row.h + pad,
            header,
            sep_top,
            cells,
            cols,
            rows,
            body,
            sep_bottom,
            footer: footer_row,
            link,
            more,
            has_footer: footer.is_some(),
            dpi,
        }
    }

    /// The item or the footer link under a point of the glass.
    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        if let Some(i) = self.cells.iter().position(|c| c.contains(x, y)) {
            return Some(Hit::Item(i));
        }
        (self.has_footer && self.link.contains(x, y)).then_some(Hit::Footer)
    }

    /// The thumbnail's box of item `i`: centred at the top of its cell, [`THUMB`] on a side.
    pub fn thumb(&self, i: usize) -> IRect {
        let c = self.cells[i];
        let side = px(THUMB, self.dpi);
        IRect {
            x: c.x + (c.w - side) / 2,
            y: c.y + px(THUMB_TOP, self.dpi),
            w: side,
            h: side,
        }
    }

    /// The box of the two lines of the name of item `i`, under its thumbnail.
    pub fn name(&self, i: usize) -> IRect {
        let c = self.cells[i];
        let thumb = self.thumb(i);
        let top = thumb.y + thumb.h + px(NAME_GAP, self.dpi);
        let side = px(2, self.dpi);
        IRect {
            x: c.x + side,
            y: top,
            w: c.w - 2 * side,
            h: (c.y + c.h - top - side).max(0),
        }
    }
}
