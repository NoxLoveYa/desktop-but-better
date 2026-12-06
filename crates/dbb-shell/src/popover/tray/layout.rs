//! The boxes of the tray popover: the grid of cells and the focus steps through it.

use super::super::{pin_box, pin_room, IRect};
use super::{px, style, CELL, COLS, COLS_MANY, FEW, MAX_SHOWN, MIN_W};

/// How many icons a row holds when `count` are shown.
pub fn columns(count: usize) -> usize {
    (if count <= FEW { COLS } else { COLS_MANY })
        .min(count)
        .max(1)
}

/// Where everything is, in glass pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    /// The first row: the tip on the left, the pin at the right end.
    pub header: IRect,
    pub separator: IRect,
    /// One cell per icon, row by row.
    pub cells: Vec<IRect>,
    pub cols: usize,
    pub pin: IRect,
}

impl Layout {
    /// `count` icons (at least one cell row is made); `hint_w`: the width of the header's resting text.
    pub fn new(dpi: u32, count: usize, hint_w: i32) -> Self {
        let count = count.min(MAX_SHOWN);
        let (pad, inset) = (px(style::PAD, dpi), px(style::ROW_PAD_X, dpi));
        let cols = columns(count);
        let cell = px(CELL, dpi);
        let grid_w = cols as i32 * cell;
        let header_min = 2 * (pad + inset) + hint_w + pin_room(dpi);
        let w = px(MIN_W, dpi)
            .max(2 * pad + grid_w)
            .max(header_min.min(px(style::MAX_WIDTH, dpi)));
        let header = IRect {
            x: pad,
            y: pad,
            w: w - 2 * pad,
            h: px(style::ROW_H, dpi),
        };
        let separator = IRect {
            x: pad,
            y: header.y + header.h,
            w: w - 2 * pad,
            h: px(style::SEPARATOR_H, dpi),
        };
        let x0 = pad + (w - 2 * pad - grid_w) / 2;
        let y0 = separator.y + separator.h;
        let cells: Vec<IRect> = (0..count)
            .map(|i| IRect {
                x: x0 + (i % cols) as i32 * cell,
                y: y0 + (i / cols) as i32 * cell,
                w: cell,
                h: cell,
            })
            .collect();
        let rows = count.div_ceil(cols).max(1) as i32;
        Self {
            w,
            h: y0 + rows * cell + pad,
            header,
            separator,
            cells,
            cols,
            pin: pin_box(header, dpi),
        }
    }

    /// The icon under a point of the glass.
    pub fn icon_at(&self, x: i32, y: i32) -> Option<usize> {
        self.cells.iter().position(|c| c.contains(x, y))
    }

    /// The picture's box inside a cell (centred), `icon` pixels on a side.
    pub fn picture(&self, i: usize, icon: i32) -> IRect {
        let c = self.cells[i];
        IRect {
            x: c.x + (c.w - icon) / 2,
            y: c.y + (c.h - icon) / 2,
            w: icon,
            h: icon,
        }
    }

    /// The cell of the icon one step on in `dir` from `from`, staying inside the grid: `Left`/`Right` walk the row and carry
    /// on into the next, `Up`/`Down` keep the column.
    pub fn step(&self, from: usize, dir: Step) -> usize {
        let n = self.cells.len();
        if n == 0 {
            return 0;
        }
        match dir {
            Step::Prev => from.saturating_sub(1),
            Step::Next => (from + 1).min(n - 1),
            Step::Up => {
                if from >= self.cols {
                    from - self.cols
                } else {
                    from
                }
            }
            Step::Down => {
                if from + self.cols < n {
                    from + self.cols
                } else {
                    from
                }
            }
            Step::First => 0,
            Step::Last => n - 1,
        }
    }
}

/// A move of the keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Prev,
    Next,
    Up,
    Down,
    First,
    Last,
}
