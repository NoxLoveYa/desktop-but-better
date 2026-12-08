//! Selection, arming, Esc and Tab behaviour of the panel (§8.3).
//!
//! The keyboard focus is always in the text field; [`Nav`] holds the separate selection highlight (a [`Focus`]) and the
//! one armed power row. It is pure: the caller passes the rows, the tile count and the clock.

use crate::catalog::Kind;
use crate::intent::Power;
use crate::view::{Focus, FooterItem, Row};

/// Columns of the pinned grid (§6).
pub const GRID_COLUMNS: usize = 6;
/// How long an armed row waits for its second Enter, in milliseconds (§7).
pub const ARM_MS: u64 = 3_000;

const FOOTER: [FooterItem; 3] = [
    FooterItem::Account,
    FooterItem::WindowsStart,
    FooterItem::Power,
];

/// A selection move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    /// Tab (`back` is Shift+Tab): the first row of the next or previous section, the grid, then the footer items.
    Tab {
        back: bool,
    },
    Home,
    End,
}

/// What Enter did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnterResult {
    /// Open the selection ([`Nav::focus`] says which).
    Act,
    /// A power row was armed; the second Enter acts.
    Armed,
    /// Nothing is selected.
    Nothing,
}

/// What Esc did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscResult {
    /// The query was not empty: clear it (the caller then calls [`Nav::reset`]).
    ClearQuery,
    Close,
}

#[derive(Clone, Copy, Debug)]
struct Armed {
    row: usize,
    until: u64,
}

/// The selection state.
#[derive(Clone, Debug)]
pub struct Nav {
    /// Maps a row key to its power action (`actions::power_of`); only `Kind::Action` rows are asked.
    power_of: fn(&str) -> Option<Power>,
    focus: Option<Focus>,
    query_empty: bool,
    armed: Option<Armed>,
}

impl Nav {
    /// A selection with nothing chosen yet; `power_of` is `actions::power_of`.
    pub fn new(power_of: fn(&str) -> Option<Power>) -> Self {
        Nav {
            power_of,
            focus: None,
            query_empty: true,
            armed: None,
        }
    }

    /// The rows or the query changed: the selection goes to the top hit (first row) for a query, to the field for an
    /// empty query, and any arming ends.
    pub fn reset(&mut self, rows: &[Row], _tiles: usize, query_empty: bool) {
        self.query_empty = query_empty;
        self.armed = None;
        self.focus = Some(if !query_empty && !rows.is_empty() {
            Focus::Row(0)
        } else {
            Focus::Field
        });
    }

    /// The selection highlight.
    pub fn focus(&self) -> Option<Focus> {
        self.focus
    }

    /// The row waiting for its second Enter, for `Row::armed`.
    pub fn armed_row(&self) -> Option<usize> {
        self.armed.map(|a| a.row)
    }

    /// Whether the selection is in the pinned grid (Left and Right then move tiles, not the caret).
    pub fn in_grid(&self) -> bool {
        matches!(self.focus, Some(Focus::Tile(_)))
    }

    /// Puts the selection on `f` (hover, click). Ends the arming when the selection moves.
    pub fn select(&mut self, f: Focus) {
        if self.focus != Some(f) {
            self.armed = None;
        }
        self.focus = Some(f);
    }

    /// Moves the selection and returns it. Any move ends the arming. `page` is the rows visible
    /// (`Geometry::rows_visible`). Left and Right outside the grid and the footer leave the selection (the caret
    /// moves).
    pub fn step(&mut self, m: Move, rows: &[Row], tiles: usize, page: usize) -> Focus {
        let tiles = if self.query_empty { tiles } else { 0 };
        let cur = normalize(self.focus.unwrap_or(Focus::Field), rows.len(), tiles);
        let next = match m {
            Move::Up => up(cur, rows.len(), tiles, self.query_empty),
            Move::Down => down(cur, rows.len(), tiles, self.query_empty),
            Move::Left | Move::Right => sideways(cur, tiles, m == Move::Right),
            Move::PageUp | Move::PageDown => {
                paged(cur, rows.len(), page.max(1), m == Move::PageDown)
            }
            Move::Home | Move::End => ends(cur, rows.len(), tiles, m == Move::End),
            Move::Tab { back } => tab(cur, rows, tiles, self.query_empty, back),
        };
        if Some(next) != self.focus {
            self.armed = None;
        }
        self.focus = Some(next);
        next
    }

    /// Enter. A power row that needs a second Enter is armed by the first one (`Armed`, 3 s); the second one gives
    /// `Act`. Everything else gives `Act`. With the field selected and a query, the top hit is the selection.
    pub fn enter(&mut self, rows: &[Row], now_ms: u64) -> EnterResult {
        let mut focus = self.focus.unwrap_or(Focus::Field);
        if focus == Focus::Field && !self.query_empty && !rows.is_empty() {
            focus = Focus::Row(0);
            self.focus = Some(focus);
        }
        match focus {
            Focus::Field => EnterResult::Nothing,
            Focus::Tile(_) | Focus::Footer(_) => EnterResult::Act,
            Focus::Row(i) => match rows.get(i) {
                None => EnterResult::Nothing,
                Some(row) if self.needs_arming(row) => self.arm_or_act(i, now_ms),
                Some(_) => EnterResult::Act,
            },
        }
    }

    /// Any key other than Enter: ends the arming. `true` when a row was armed (redraw).
    pub fn disarm(&mut self) -> bool {
        self.armed.take().is_some()
    }

    /// The clock: ends an arming older than 3 s. `true` when it ended (redraw).
    pub fn tick(&mut self, now_ms: u64) -> bool {
        match self.armed {
            Some(a) if now_ms >= a.until => {
                self.armed = None;
                true
            }
            _ => false,
        }
    }

    /// Esc: with a query it clears it, otherwise the panel closes. Either way the arming ends.
    pub fn esc(&mut self, query_empty: bool) -> EscResult {
        self.armed = None;
        if query_empty {
            EscResult::Close
        } else {
            EscResult::ClearQuery
        }
    }

    fn needs_arming(&self, row: &Row) -> bool {
        row.kind == Kind::Action && (self.power_of)(&row.key).is_some_and(Power::arms_first)
    }

    fn arm_or_act(&mut self, row: usize, now_ms: u64) -> EnterResult {
        if self.armed.is_some_and(|a| a.row == row && now_ms < a.until) {
            self.armed = None;
            EnterResult::Act
        } else {
            self.armed = Some(Armed {
                row,
                until: now_ms.saturating_add(ARM_MS),
            });
            EnterResult::Armed
        }
    }
}

/// Clamps a stale focus to what exists.
fn normalize(f: Focus, rows: usize, tiles: usize) -> Focus {
    match f {
        Focus::Row(_) if rows == 0 => Focus::Field,
        Focus::Row(i) => Focus::Row(i.min(rows - 1)),
        Focus::Tile(_) if tiles == 0 => Focus::Field,
        Focus::Tile(i) => Focus::Tile(i.min(tiles - 1)),
        other => other,
    }
}

/// The item above the footer: the last row, else the last tile, else the field.
fn above_footer(rows: usize, tiles: usize) -> Focus {
    if rows > 0 {
        Focus::Row(rows - 1)
    } else if tiles > 0 {
        Focus::Tile(tiles - 1)
    } else {
        Focus::Field
    }
}

fn up(cur: Focus, rows: usize, tiles: usize, query_empty: bool) -> Focus {
    match cur {
        Focus::Tile(i) if i >= GRID_COLUMNS => Focus::Tile(i - GRID_COLUMNS),
        Focus::Tile(_) => Focus::Field,
        Focus::Row(i) if i > 0 => Focus::Row(i - 1),
        Focus::Row(_) if !query_empty && rows > 0 => Focus::Row(0),
        Focus::Row(_) if tiles > 0 => Focus::Tile(tiles - 1),
        Focus::Row(_) => Focus::Field,
        Focus::Footer(_) => above_footer(rows, tiles),
        Focus::Field => Focus::Field,
    }
}

fn down(cur: Focus, rows: usize, tiles: usize, query_empty: bool) -> Focus {
    match cur {
        Focus::Field if query_empty && tiles > 0 => Focus::Tile(0),
        Focus::Field if rows > 0 => Focus::Row(0),
        Focus::Tile(i) if i + GRID_COLUMNS < tiles => Focus::Tile(i + GRID_COLUMNS),
        // A shorter last grid row: land on its last tile.
        Focus::Tile(i) if i / GRID_COLUMNS < (tiles - 1) / GRID_COLUMNS => Focus::Tile(tiles - 1),
        Focus::Tile(_) if rows > 0 => Focus::Row(0),
        Focus::Row(i) if i + 1 < rows => Focus::Row(i + 1),
        other => other,
    }
}

fn sideways(cur: Focus, tiles: usize, right: bool) -> Focus {
    match cur {
        Focus::Tile(i) if right => Focus::Tile((i + 1).min(tiles - 1)),
        Focus::Tile(i) => Focus::Tile(i.saturating_sub(1)),
        Focus::Footer(item) => {
            let at = FOOTER.iter().position(|f| *f == item).unwrap_or(0);
            let to = if right {
                (at + 1).min(FOOTER.len() - 1)
            } else {
                at.saturating_sub(1)
            };
            Focus::Footer(FOOTER[to])
        }
        other => other,
    }
}

fn paged(cur: Focus, rows: usize, page: usize, down: bool) -> Focus {
    match cur {
        Focus::Row(i) if down => Focus::Row((i + page).min(rows - 1)),
        Focus::Row(i) => Focus::Row(i.saturating_sub(page)),
        other => other,
    }
}

fn ends(cur: Focus, rows: usize, tiles: usize, end: bool) -> Focus {
    match cur {
        Focus::Tile(_) => Focus::Tile(if end { tiles - 1 } else { 0 }),
        Focus::Row(_) => Focus::Row(if end { rows - 1 } else { 0 }),
        Focus::Footer(_) => Focus::Footer(FOOTER[if end { FOOTER.len() - 1 } else { 0 }]),
        Focus::Field => Focus::Field,
    }
}

/// The position of a focus in the Tab order: field, grid, rows, footer.
fn ordinal(f: Focus, rows: usize, tiles: usize) -> usize {
    match f {
        Focus::Field => 0,
        Focus::Tile(i) => 1 + i,
        Focus::Row(i) => 1 + tiles + i,
        Focus::Footer(item) => {
            1 + tiles + rows + FOOTER.iter().position(|f| *f == item).unwrap_or(0)
        }
    }
}

/// The Tab stops in order: the field (empty query only), the grid, the first row of each section, the footer.
fn tab_stops(rows: &[Row], tiles: usize, query_empty: bool) -> Vec<Focus> {
    let mut stops = Vec::new();
    if query_empty {
        stops.push(Focus::Field);
    }
    if tiles > 0 {
        stops.push(Focus::Tile(0));
    }
    for (i, row) in rows.iter().enumerate() {
        if i == 0 || rows[i - 1].section != row.section {
            stops.push(Focus::Row(i));
        }
    }
    stops.extend(FOOTER.iter().map(|f| Focus::Footer(*f)));
    stops
}

fn tab(cur: Focus, rows: &[Row], tiles: usize, query_empty: bool, back: bool) -> Focus {
    let stops = tab_stops(rows, tiles, query_empty);
    let at = ordinal(cur, rows.len(), tiles);
    let ord = |f: &Focus| ordinal(*f, rows.len(), tiles);
    let found = if back {
        stops.iter().rev().find(|f| ord(f) < at)
    } else {
        stops.iter().find(|f| ord(f) > at)
    };
    // Past the last stop (or before the first) the cycle wraps.
    *found.unwrap_or(if back { stops.last() } else { stops.first() }.unwrap_or(&Focus::Field))
}

#[cfg(test)]
mod tests;
