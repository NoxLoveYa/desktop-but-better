//! The boxes of the calendar popover and what the pointer can press.

use super::super::pin_box;
use super::{
    px, IRect, BUTTON, BUTTON_GAP, COLS, COL_MAX_FACTOR, COL_MIN, COL_PAD, DAY_H, DAY_PLATE_INSET,
    HEADER_GAP, HEADER_H, PAD, PAD_X, ROWS, TITLE_GAP, WEEKDAY_H,
};

/// What the pointer can press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Prev,
    Next,
    /// The month title: back to today's month.
    Title,
    /// The day cell of grid row and column: it lights under the pointer (and does nothing when clicked).
    Day(usize, usize),
}

/// Where everything is, in glass pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    pub(super) col_w: i32,
    /// The left edge of the content (the right edge is as far from `w`).
    pub(super) pad_x: i32,
    weekday_y: i32,
    weekday_h: i32,
    pub(super) grid_y: i32,
    pub(super) row_h: i32,
    plate_inset: i32,
    prev: IRect,
    next: IRect,
    title: IRect,
    /// The pin button, at the right end of the header, after the month buttons.
    pub pin: IRect,
}

impl Layout {
    /// `text_w`: the widest of a day number and a weekday name, in device pixels.
    pub fn new(dpi: u32, text_w: i32) -> Self {
        let (pad, pad_x) = (px(PAD, dpi), px(PAD_X, dpi));
        let col_min = px(COL_MIN, dpi);
        let col_w = col_min
            .max(text_w + px(COL_PAD, dpi))
            .min(col_min * COL_MAX_FACTOR);
        let w = 2 * pad_x + COLS as i32 * col_w;
        let button = px(BUTTON, dpi);
        let header_h = px(HEADER_H, dpi);
        let button_y = pad + (header_h - button) / 2;
        let pin = pin_box(
            IRect {
                x: pad_x,
                y: pad,
                w: w - 2 * pad_x,
                h: header_h,
            },
            dpi,
        );
        let next = IRect {
            x: pin.x - px(BUTTON_GAP, dpi) - button,
            y: button_y,
            w: button,
            h: button,
        };
        let prev = IRect {
            x: next.x - px(BUTTON_GAP, dpi) - button,
            ..next
        };
        let title = IRect {
            x: pad_x,
            y: button_y,
            w: (prev.x - px(TITLE_GAP, dpi) - pad_x).max(0),
            h: button,
        };
        let weekday_y = pad + header_h + px(HEADER_GAP, dpi);
        let weekday_h = px(WEEKDAY_H, dpi);
        let row_h = px(DAY_H, dpi);
        let grid_y = weekday_y + weekday_h;
        let plate_inset = px(DAY_PLATE_INSET, dpi);
        Self {
            w,
            h: grid_y + ROWS as i32 * row_h + pad,
            col_w,
            pad_x,
            weekday_y,
            weekday_h,
            grid_y,
            row_h,
            plate_inset,
            prev,
            next,
            title,
            pin,
        }
    }

    /// The box of a target (a day's plate sits `plate_inset` inside its cell, so neighbouring plates do not touch).
    pub fn rect(&self, target: Target) -> IRect {
        match target {
            Target::Prev => self.prev,
            Target::Next => self.next,
            Target::Title => self.title,
            Target::Day(row, col) => {
                let c = self.cell(row, col);
                IRect {
                    x: c.x + self.plate_inset,
                    y: c.y + self.plate_inset,
                    w: (c.w - 2 * self.plate_inset).max(1),
                    h: (c.h - 2 * self.plate_inset).max(1),
                }
            }
        }
    }

    pub fn weekday(&self, col: usize) -> IRect {
        IRect {
            x: self.pad_x + col as i32 * self.col_w,
            y: self.weekday_y,
            w: self.col_w,
            h: self.weekday_h,
        }
    }

    pub fn cell(&self, row: usize, col: usize) -> IRect {
        IRect {
            x: self.pad_x + col as i32 * self.col_w,
            y: self.grid_y + row as i32 * self.row_h,
            w: self.col_w,
            h: self.row_h,
        }
    }

    /// The button, the title or the day cell at a point of the glass.
    pub fn target_at(&self, x: i32, y: i32) -> Option<Target> {
        if let Some(t) = [Target::Prev, Target::Next, Target::Title]
            .into_iter()
            .find(|t| self.rect(*t).contains(x, y))
        {
            return Some(t);
        }
        let (dx, dy) = (x - self.pad_x, y - self.grid_y);
        if dx < 0 || dy < 0 || self.col_w <= 0 || self.row_h <= 0 {
            return None;
        }
        let (col, row) = ((dx / self.col_w) as usize, (dy / self.row_h) as usize);
        (col < COLS && row < ROWS).then_some(Target::Day(row, col))
    }
}
