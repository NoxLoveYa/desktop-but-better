//! Selection, arming, Esc and Tab behaviour of the panel (§8.3).
//!
//! The keyboard focus is always in the text field; [`Nav`] holds the separate selection highlight (a [`Focus`]) and the
//! one armed power row. It is pure: the caller passes the rows, the tile count and the clock.

use crate::catalog::Kind;
use crate::intent::Power;
use crate::view::{Focus, FooterItem, Row};

/// Columns of the pinned grid (§6).
pub const GRID_COLUMNS: usize = 6;
/// Tiles shown at most (6 columns by 3 rows); the layout and the selection both stop here.
pub const GRID_MAX: usize = 18;
/// How long an armed row waits for its second Enter, in milliseconds (§7).
pub const ARM_MS: u64 = 3_000;

/// The footer items in their Tab and Left/Right order.
pub(crate) const FOOTER: [FooterItem; 3] = [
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

/// The armed row is kept by its key, never by its index: rows may arrive above it while it waits (§8.5).
#[derive(Clone, Debug)]
struct Armed {
    key: String,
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
    /// The keys of the rows the selection index points into (the last rows passed to `reset` or `rows_changed`).
    keys: Vec<String>,
    /// Whether a query selects its first row by itself. Off for the command modes' bare prefixes (`>`, `?`,
    /// `kill `), where Enter with the field selected does nothing (`launcher-extras.md` §3.7).
    default_selection: bool,
}

impl Nav {
    /// A selection with nothing chosen yet; `power_of` is `actions::power_of`.
    pub fn new(power_of: fn(&str) -> Option<Power>) -> Self {
        Nav {
            power_of,
            focus: None,
            query_empty: true,
            armed: None,
            keys: Vec::new(),
            default_selection: true,
        }
    }

    /// Whether a query selects its first row ([`Nav::reset`]) and Enter on the field acts on it ([`Nav::enter`]).
    /// Takes effect at the next call of either.
    pub fn set_default_selection(&mut self, on: bool) {
        self.default_selection = on;
    }

    /// The row Enter acts on: the selected row, or the first one when the field is selected over a query.
    pub fn enter_row(&self, rows: &[Row]) -> Option<usize> {
        match self.focus.unwrap_or(Focus::Field) {
            Focus::Row(i) => (i < rows.len()).then_some(i),
            Focus::Field if !self.query_empty && self.default_selection && !rows.is_empty() => {
                Some(0)
            }
            _ => None,
        }
    }

    /// The rows or the query changed: the selection goes to the top hit (first row) for a query, to the field for an
    /// empty query, and any arming ends.
    pub fn reset(&mut self, rows: &[Row], _tiles: usize, query_empty: bool) {
        self.query_empty = query_empty;
        self.armed = None;
        self.keys = row_keys(rows);
        self.focus = Some(
            if !query_empty && !rows.is_empty() && self.default_selection {
                Focus::Row(0)
            } else {
                Focus::Field
            },
        );
    }

    /// The selection highlight.
    pub fn focus(&self) -> Option<Focus> {
        self.focus
    }

    /// Rows or tiles arrived, left or reordered while the query stayed: the selection stays on the same row (found by
    /// its key; the nearest index when the key is gone, the field when no row is left) and does not jump to the top
    /// hit. The arming ends only when its row is gone.
    pub fn rows_changed(&mut self, rows: &[Row], tiles: usize) {
        let tiles = if self.query_empty {
            tiles.min(GRID_MAX)
        } else {
            0
        };
        self.focus = self.focus.map(|f| match f {
            Focus::Row(i) => {
                let key = self.keys.get(i);
                let found = key.and_then(|k| rows.iter().position(|r| r.key == *k));
                normalize(Focus::Row(found.unwrap_or(i)), rows.len(), tiles)
            }
            other => normalize(other, rows.len(), tiles),
        });
        if let Some(a) = &self.armed {
            if !rows.iter().any(|r| r.key == a.key) {
                self.armed = None;
            }
        }
        self.keys = row_keys(rows);
    }

    /// The index in `rows` of the row waiting for its second Enter, for `Row::armed`.
    pub fn armed_row(&self, rows: &[Row]) -> Option<usize> {
        let armed = self.armed.as_ref()?;
        rows.iter().position(|r| r.key == armed.key)
    }

    /// Whether Left and Right move the selection (tiles and footer items) instead of the caret. The caller sends
    /// them to the field's caret when this is `false`. Home and End in a query belong to the caret as well: a
    /// selected row stays put ([`Nav::step`]).
    pub fn arrows_move_selection(&self) -> bool {
        matches!(self.focus, Some(Focus::Tile(_) | Focus::Footer(_)))
    }

    /// Puts the selection on `f` (hover, click). Ends the arming when the selection moves; selecting the same item
    /// again (the mouse resting on it) keeps it.
    pub fn select(&mut self, f: Focus) {
        if self.focus != Some(f) {
            self.armed = None;
        }
        self.focus = Some(f);
    }

    /// Moves the selection and returns it. Any key ends the arming, moved or not. `page` is the rows visible
    /// (`Geometry::rows_visible`). Left and Right outside the grid and the footer leave the selection (the caret
    /// moves); so do Home and End on a row in a query. At most [`GRID_MAX`] tiles count.
    pub fn step(&mut self, m: Move, rows: &[Row], tiles: usize, page: usize) -> Focus {
        let tiles = if self.query_empty {
            tiles.min(GRID_MAX)
        } else {
            0
        };
        let cur = normalize(self.focus.unwrap_or(Focus::Field), rows.len(), tiles);
        let next = match m {
            Move::Up => up(cur, rows.len(), tiles, self.query_empty),
            Move::Down => down(cur, rows.len(), tiles, self.query_empty),
            Move::Left | Move::Right => sideways(cur, tiles, m == Move::Right),
            Move::PageUp | Move::PageDown => {
                paged(cur, rows.len(), page.max(1), m == Move::PageDown)
            }
            Move::Home | Move::End => {
                ends(cur, rows.len(), tiles, m == Move::End, self.query_empty)
            }
            Move::Tab { back } => tab(cur, rows, tiles, self.query_empty, back),
        };
        self.armed = None;
        self.focus = Some(next);
        next
    }

    /// Enter. A power row that needs a second Enter is armed by the first one (`Armed`, 3 s); the second one gives
    /// `Act` only on the same row (by key) within 3 s. Everything else gives `Act`. With the field selected and a
    /// query, the top hit is the selection. `now_ms` is a monotonic 64-bit clock in milliseconds (never wall time).
    pub fn enter(&mut self, rows: &[Row], now_ms: u64) -> EnterResult {
        let mut focus = self.focus.unwrap_or(Focus::Field);
        if focus == Focus::Field && self.enter_row(rows).is_some() {
            focus = Focus::Row(0);
            self.focus = Some(focus);
        }
        match focus {
            Focus::Field => EnterResult::Nothing,
            Focus::Tile(_) | Focus::Footer(_) => EnterResult::Act,
            Focus::Row(i) => match rows.get(i) {
                None => EnterResult::Nothing,
                Some(row) if self.needs_arming(row) => self.arm_or_act(row, now_ms),
                Some(_) => EnterResult::Act,
            },
        }
    }

    /// Any key other than Enter: ends the arming. `true` when a row was armed (redraw).
    pub fn disarm(&mut self) -> bool {
        self.armed.take().is_some()
    }

    /// The clock: ends an arming older than 3 s. `true` when it ended (redraw). `now_ms` is the same monotonic
    /// 64-bit clock as for [`Nav::enter`].
    pub fn tick(&mut self, now_ms: u64) -> bool {
        match &self.armed {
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

    /// Power rows that end the session and every program row of the kill mode arm first. The session never lets an
    /// elevated program's row reach `enter` (it shows "Needs administrator" instead).
    fn needs_arming(&self, row: &Row) -> bool {
        match row.kind {
            Kind::Action => (self.power_of)(&row.key).is_some_and(Power::arms_first),
            Kind::Process => true,
            _ => false,
        }
    }

    fn arm_or_act(&mut self, row: &Row, now_ms: u64) -> EnterResult {
        let same = |a: &Armed| a.key == row.key && now_ms < a.until;
        if self.armed.as_ref().is_some_and(same) {
            self.armed = None;
            EnterResult::Act
        } else {
            self.armed = Some(Armed {
                key: row.key.clone(),
                until: now_ms.saturating_add(ARM_MS),
            });
            EnterResult::Armed
        }
    }
}

fn row_keys(rows: &[Row]) -> Vec<String> {
    rows.iter().map(|r| r.key.clone()).collect()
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

fn ends(cur: Focus, rows: usize, tiles: usize, end: bool, query_empty: bool) -> Focus {
    match cur {
        Focus::Tile(_) => Focus::Tile(if end { tiles - 1 } else { 0 }),
        // In a query Home and End edit the caret (§8.3); the selection stays.
        Focus::Row(_) if !query_empty => cur,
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
