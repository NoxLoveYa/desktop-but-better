//! The keyboard and pointer state machine of a menu cascade (docs/shell-design.md 9, W11): which row is selected on
//! which level, which submenus are open, and what a key, a hover or a click does. Pure: no windows, no timers (the
//! host arms one when [`Nav::timer`] says so).
//!
//! * A **level** is one open menu: level 0 is the root, level `k` the submenu of a row of level `k - 1`, or the
//!   context rows of such a row (opened by a right press, [`Nav::context`]). The keyboard always acts on the deepest
//!   level. Delete picks the `delete_id` of the selected row.
//! * Only enabled items can be selected; headers, separators and disabled rows are skipped by Up, Down, Home and End.
//! * Hovering a submenu row, or any row of a level that has a submenu open, arms a short delay ([`Pending`]); when it
//!   runs out the submenu opens (or the open one closes, if the pointer rests on another row). Moving into the open
//!   submenu cancels it, so a pointer that crosses a neighbouring row on its way to the submenu does not close it.

use super::model::{MenuModel, Row};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    Enter,
    Space,
    Escape,
    Delete,
}

/// What an input did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Out {
    /// Nothing visible changed.
    Idle,
    /// A selection moved or a level opened or closed: draw again.
    Changed,
    /// An item was picked: its id. The menu is done.
    Pick(u32),
    /// The menu is done without a pick (Escape on the root).
    Close,
}

/// What to do with the submenu delay timer after an input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timer {
    Keep,
    Arm,
    Cancel,
}

/// A submenu change waiting for the hover delay: open the submenu of `row` on `level` (or close the one that is open).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pending {
    pub level: usize,
    pub row: usize,
}

#[derive(Clone, Debug)]
struct Level {
    /// The row of the level below that opened this one (unused for level 0).
    parent_row: usize,
    /// The level shows the context rows of its parent row, not its submenu.
    context: bool,
    selected: Option<usize>,
}

pub struct Nav {
    model: MenuModel,
    levels: Vec<Level>,
    pending: Option<Pending>,
    /// Counts how often `pending` was set to something new, so an unchanged hover does not restart the timer.
    stamp: u64,
    armed: Option<u64>,
}

impl Nav {
    pub fn new(model: MenuModel) -> Self {
        Self {
            model,
            levels: vec![Level {
                parent_row: usize::MAX,
                context: false,
                selected: None,
            }],
            pending: None,
            stamp: 0,
            armed: None,
        }
    }

    /// Number of open levels (at least 1).
    pub fn depth(&self) -> usize {
        self.levels.len()
    }

    /// The rows of `level`; empty for a level that is not open.
    pub fn rows(&self, level: usize) -> &[Row] {
        if level >= self.levels.len() {
            return &[];
        }
        let mut m = &self.model;
        for l in &self.levels[1..=level] {
            match m.rows.get(l.parent_row) {
                Some(Row::Item {
                    submenu, context, ..
                }) => match if l.context { context } else { submenu } {
                    Some(s) => m = s,
                    None => return &[],
                },
                _ => return &[],
            }
        }
        &m.rows
    }

    /// Whether `level` shows the context rows of its opener (not a submenu).
    pub fn is_context(&self, level: usize) -> bool {
        self.levels.get(level).is_some_and(|l| l.context)
    }

    pub fn selected(&self, level: usize) -> Option<usize> {
        self.levels.get(level).and_then(|l| l.selected)
    }

    /// The row of `level` that its open submenu came from.
    pub fn opener(&self, level: usize) -> Option<usize> {
        self.levels.get(level + 1).map(|l| l.parent_row)
    }

    #[cfg(test)]
    pub fn pending(&self) -> Option<Pending> {
        self.pending
    }

    /// Whether the delay timer must be started, stopped or left alone after the last input.
    pub fn timer(&mut self) -> Timer {
        match (self.pending, self.armed) {
            (Some(_), a) if a != Some(self.stamp) => {
                self.armed = Some(self.stamp);
                Timer::Arm
            }
            (None, Some(_)) => {
                self.armed = None;
                Timer::Cancel
            }
            _ => Timer::Keep,
        }
    }

    fn selectable(&self, level: usize) -> Vec<usize> {
        self.rows(level)
            .iter()
            .enumerate()
            .filter(|(_, r)| r.selectable())
            .map(|(i, _)| i)
            .collect()
    }

    fn set_pending(&mut self, p: Option<Pending>) {
        if p != self.pending {
            if p.is_some() {
                self.stamp += 1;
            }
            self.pending = p;
        }
    }

    /// Selects `row` on `level`; `Changed` when it was not selected.
    fn select(&mut self, level: usize, row: Option<usize>) -> Out {
        if self.levels[level].selected == row {
            return Out::Idle;
        }
        self.levels[level].selected = row;
        Out::Changed
    }

    /// Closes the levels above `level`.
    fn truncate(&mut self, level: usize) -> bool {
        let closed = self.levels.len() > level + 1;
        self.levels.truncate(level + 1);
        closed
    }

    /// Opens the submenu of `row` on `level` (its context rows when `context`), closing deeper levels first. With
    /// `first`, its first selectable row is selected (the keyboard way in).
    fn open_level(&mut self, level: usize, row: usize, first: bool, context: bool) -> Out {
        self.truncate(level);
        self.levels[level].selected = Some(row);
        self.set_pending(None);
        self.levels.push(Level {
            parent_row: row,
            context,
            selected: None,
        });
        if self.rows(level + 1).is_empty() {
            self.levels.pop();
            return Out::Idle;
        }
        if first {
            let top = self.selectable(level + 1).first().copied();
            self.levels[level + 1].selected = top;
        }
        Out::Changed
    }

    /// Enter, Space, a click or a single access key on the selected row of `level`.
    fn activate(&mut self, level: usize, first: bool) -> Out {
        let Some(row) = self.selected(level) else {
            return Out::Idle;
        };
        match self.rows(level).get(row) {
            Some(r) if r.opens().is_some() => {
                if self.opener(level) == Some(row) {
                    return Out::Idle;
                }
                self.open_level(level, row, first, false)
            }
            Some(Row::Item {
                id, enabled: true, ..
            }) => Out::Pick(*id),
            _ => Out::Idle,
        }
    }

    /// Delete: picks the `delete_id` of the selected row of `level`; a row without one does nothing.
    fn delete(&self, level: usize) -> Out {
        self.selected(level)
            .and_then(|row| self.rows(level).get(row))
            .and_then(Row::delete)
            .map_or(Out::Idle, Out::Pick)
    }

    /// A right press on `row` of `level`: the row is selected and its context rows open as the next level. A row
    /// without context rows (or a disabled one) does nothing; so does a row whose context level is already open.
    pub fn context(&mut self, level: usize, row: usize) -> Out {
        let has = self
            .rows(level)
            .get(row)
            .is_some_and(|r| r.context_rows().is_some());
        if !has || (self.opener(level) == Some(row) && self.is_context(level + 1)) {
            return Out::Idle;
        }
        self.open_level(level, row, false, true)
    }

    /// Moves the selection of the deepest level `dir` (+1 or -1) selectable rows, wrapping.
    fn step(&mut self, dir: i32) -> Out {
        let level = self.levels.len() - 1;
        let items = self.selectable(level);
        if items.is_empty() {
            return Out::Idle;
        }
        let next = match self
            .selected(level)
            .and_then(|s| items.iter().position(|&i| i == s))
        {
            None if dir > 0 => items[0],
            None => items[items.len() - 1],
            Some(p) => items[(p as i32 + dir).rem_euclid(items.len() as i32) as usize],
        };
        self.select(level, Some(next))
    }

    fn edge(&mut self, last: bool) -> Out {
        let level = self.levels.len() - 1;
        let items = self.selectable(level);
        let pick = if last { items.last() } else { items.first() }.copied();
        match pick {
            Some(i) => self.select(level, Some(i)),
            None => Out::Idle,
        }
    }

    /// Closes the deepest level; its opener stays selected on the level below.
    fn pop(&mut self) -> Out {
        if self.levels.len() < 2 {
            return Out::Idle;
        }
        let closed = self.levels.pop().map_or(0, |l| l.parent_row);
        let level = self.levels.len() - 1;
        self.levels[level].selected = Some(closed);
        self.set_pending(None);
        Out::Changed
    }

    /// A key on the deepest level.
    pub fn key(&mut self, key: Key) -> Out {
        self.set_pending(None);
        let level = self.levels.len() - 1;
        match key {
            Key::Down => self.step(1),
            Key::Up => self.step(-1),
            Key::Home => self.edge(false),
            Key::End => self.edge(true),
            Key::Right => match self.selected(level) {
                Some(row)
                    if self
                        .rows(level)
                        .get(row)
                        .is_some_and(|r| r.opens().is_some()) =>
                {
                    self.activate(level, true)
                }
                _ => Out::Idle,
            },
            Key::Left => self.pop(),
            Key::Enter | Key::Space => self.activate(level, true),
            Key::Delete => self.delete(level),
            Key::Escape => {
                if level > 0 {
                    self.pop()
                } else {
                    Out::Close
                }
            }
        }
    }

    /// A typed character: an access key of the deepest level. One match is picked (or opened) at once; several
    /// matches move the selection to the next one.
    pub fn char(&mut self, c: char) -> Out {
        self.set_pending(None);
        let level = self.levels.len() - 1;
        let same = |k: char| k.to_lowercase().eq(c.to_lowercase());
        let matches: Vec<usize> = self
            .rows(level)
            .iter()
            .enumerate()
            .filter(|(_, r)| matches!(r, Row::Item { enabled: true, access_key: Some(k), .. } if same(*k)))
            .map(|(i, _)| i)
            .collect();
        match matches.as_slice() {
            [] => Out::Idle,
            [only] => {
                let moved = self.select(level, Some(*only));
                match self.activate(level, true) {
                    Out::Idle => moved,
                    out => out,
                }
            }
            many => {
                let next = self
                    .selected(level)
                    .and_then(|s| many.iter().find(|&&i| i > s))
                    .unwrap_or(&many[0]);
                self.select(level, Some(*next))
            }
        }
    }

    /// The pointer is over `row` of `level` (`None`: over the level but not on a selectable row).
    pub fn hover(&mut self, level: usize, row: Option<usize>) -> Out {
        if level >= self.levels.len() {
            return Out::Idle;
        }
        let mut out = Out::Idle;
        // Pointing into a level keeps the rows that opened it lit.
        for l in 0..level {
            let opener = Some(self.levels[l + 1].parent_row);
            if self.select(l, opener) == Out::Changed {
                out = Out::Changed;
            }
        }
        if let Some(r) = row {
            if self.select(level, Some(r)) == Out::Changed {
                out = Out::Changed;
            }
        } else if self.levels.len() == level + 1 && self.select(level, None) == Out::Changed {
            out = Out::Changed;
        }
        if self.pending.is_some_and(|p| p.level < level) {
            self.set_pending(None);
        }
        if let Some(r) = row {
            let opener = self.opener(level);
            let wants_change =
                opener != Some(r) && (opener.is_some() || self.rows(level)[r].opens().is_some());
            if wants_change {
                self.set_pending(Some(Pending { level, row: r }));
            } else if opener == Some(r) || opener.is_none() {
                self.set_pending(None);
            }
        }
        out
    }

    /// The pointer is over none of the levels.
    pub fn hover_none(&mut self) -> Out {
        let level = self.levels.len() - 1;
        self.select(level, None)
    }

    /// A click (button released) on `row` of `level`.
    pub fn click(&mut self, level: usize, row: usize) -> Out {
        if level >= self.levels.len() || !self.rows(level).get(row).is_some_and(Row::selectable) {
            return Out::Idle;
        }
        self.truncate_for_click(level, row);
        let moved = self.select(level, Some(row));
        self.set_pending(None);
        match self.activate(level, false) {
            Out::Idle => moved,
            out => out,
        }
    }

    /// Clicking a row that is not the opener of the open submenu closes that submenu first.
    fn truncate_for_click(&mut self, level: usize, row: usize) {
        if self.opener(level).is_some_and(|o| o != row) {
            self.truncate(level);
        }
    }

    /// The hover delay ran out.
    pub fn fire_pending(&mut self) -> Out {
        let Some(p) = self.pending.take() else {
            return Out::Idle;
        };
        self.armed = None;
        if p.level >= self.levels.len() {
            return Out::Idle;
        }
        let closed = self.truncate(p.level);
        if self
            .rows(p.level)
            .get(p.row)
            .is_some_and(|r| r.opens().is_some())
        {
            return self.open_level(p.level, p.row, false, false);
        }
        if closed {
            Out::Changed
        } else {
            Out::Idle
        }
    }
}

#[cfg(test)]
mod tests;
