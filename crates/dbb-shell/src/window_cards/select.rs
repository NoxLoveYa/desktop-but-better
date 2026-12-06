//! Selecting a card: keyboard moves with wrap, scrolling by whole rows, and hit tests (pure).

use super::layout::CardsLayout;

/// A key's move through the cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    /// Tab: the next card, wrapping.
    Next,
    /// Shift+Tab: the previous card, wrapping.
    Prev,
}

impl Move {
    /// The move of a virtual-key code: the arrows, Home, End and Tab (Shift+Tab is [`Move::Prev`]: the caller knows the
    /// modifier).
    pub fn from_vk(vk: u32) -> Option<Move> {
        match vk {
            0x25 => Some(Move::Left),
            0x27 => Some(Move::Right),
            0x26 => Some(Move::Up),
            0x28 => Some(Move::Down),
            0x24 => Some(Move::Home),
            0x23 => Some(Move::End),
            0x09 => Some(Move::Next),
            _ => None,
        }
    }
}

/// The card selected after `mv` from `sel`, among `count` cards laid out `cols` to a row (reading order). Left, Right,
/// Tab and Shift+Tab wrap through all the cards; Up and Down keep the column and wrap between the first and the last row
/// (a last row that is shorter than the column is skipped: Up from the top lands on the row above it, Down from the row
/// above it lands on the last card). `count` 0 gives 0.
pub fn step(sel: usize, count: usize, cols: usize, mv: Move) -> usize {
    if count == 0 {
        return 0;
    }
    let cols = cols.max(1);
    let sel = sel.min(count - 1);
    match mv {
        Move::Left | Move::Prev => (sel + count - 1) % count,
        Move::Right | Move::Next => (sel + 1) % count,
        Move::Home => 0,
        Move::End => count - 1,
        Move::Down => {
            if sel + cols < count {
                sel + cols
            } else if sel / cols + 1 < count.div_ceil(cols) {
                // A row below exists but it has no card in this column.
                count - 1
            } else {
                sel % cols
            }
        }
        Move::Up => {
            if sel >= cols {
                sel - cols
            } else {
                let last_row = (count - 1) / cols;
                let at = last_row * cols + sel;
                if at < count {
                    at
                } else {
                    // The last row is shorter than this column: the row above it.
                    at.saturating_sub(cols)
                }
            }
        }
    }
}

/// The first visible row that shows `row` with the fewest rows moved: `first` itself when `row` is in view.
pub fn scroll_into_view(first: usize, row: usize, visible_rows: usize) -> usize {
    if row < first {
        row
    } else if row >= first + visible_rows.max(1) {
        row + 1 - visible_rows.max(1)
    } else {
        first
    }
}

/// The first row after scrolling by `delta` rows (positive: down), kept in `0..=rows - visible_rows`.
pub fn scrolled(first: usize, delta: i32, rows: usize, visible_rows: usize) -> usize {
    let max = rows.saturating_sub(visible_rows) as i64;
    (first as i64 + i64::from(delta)).clamp(0, max) as usize
}

/// What a point is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    /// The card's index among all the cards.
    pub index: usize,
    /// On the card's close glyph.
    pub close: bool,
}

impl CardsLayout {
    /// The visible card at (`x`, `y`) in panel pixels, and whether the point is on its close glyph.
    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        let first = self.first_index();
        self.cards
            .iter()
            .position(|r| r.card.contains(x, y))
            .map(|k| Hit {
                index: first + k,
                close: self.cards[k].close.contains(x, y),
            })
    }

    /// The selection after `mv` from `sel`, with the view scrolled to show it. Returns the new selection.
    pub fn move_selection(&mut self, sel: usize, mv: Move) -> usize {
        let next = step(sel, self.count, self.cols, mv);
        self.show(next);
        next
    }

    /// Scrolls so that card `index` is in view. Returns whether the view moved.
    pub fn show(&mut self, index: usize) -> bool {
        let row = scroll_into_view(self.first_row, self.row_of(index), self.visible_rows);
        self.set_first_row(row)
    }

    /// Scrolls by `rows` whole rows (the wheel). Returns whether the view moved.
    pub fn scroll(&mut self, rows: i32) -> bool {
        let to = scrolled(self.first_row, rows, self.rows, self.visible_rows);
        self.set_first_row(to)
    }
}

#[cfg(test)]
mod tests;
