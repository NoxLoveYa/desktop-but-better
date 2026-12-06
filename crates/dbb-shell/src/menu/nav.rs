//! The keyboard and pointer state machine of a menu cascade (docs/shell-design.md 9, W11): which row is selected on
//! which level, which submenus are open, and what a key, a hover or a click does. Pure: no windows, no timers (the
//! host arms one when [`Nav::timer`] says so).
//!
//! * A **level** is one open menu: level 0 is the root, level `k` the submenu of a row of level `k - 1`. The keyboard
//!   always acts on the deepest level.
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
                    submenu: Some(s), ..
                }) => m = s,
                _ => return &[],
            }
        }
        &m.rows
    }

    pub fn selected(&self, level: usize) -> Option<usize> {
        self.levels.get(level).and_then(|l| l.selected)
    }

    /// The row of `level` that its open submenu came from.
    pub fn opener(&self, level: usize) -> Option<usize> {
        self.levels.get(level + 1).map(|l| l.parent_row)
    }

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

    /// Opens the submenu of `row` on `level`, closing deeper levels first. With `first`, its first selectable row is
    /// selected (the keyboard way in).
    fn open_submenu(&mut self, level: usize, row: usize, first: bool) -> Out {
        self.truncate(level);
        self.levels[level].selected = Some(row);
        self.set_pending(None);
        self.levels.push(Level {
            parent_row: row,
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
                self.open_submenu(level, row, first)
            }
            Some(Row::Item {
                id, enabled: true, ..
            }) => Out::Pick(*id),
            _ => Out::Idle,
        }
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
            return self.open_submenu(p.level, p.row, false);
        }
        if closed {
            Out::Changed
        } else {
            Out::Idle
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 0 "New window" (n) | 1 header | 2 "Minimise" (m) | 3 separator | 4 "Hide" disabled | 5 "More" -> [10 "Alpha",
    /// separator, 11 "Beta", 12 "Gamma" -> [20 "Deep"]] | 6 "Quit" (q).
    fn nav() -> Nav {
        let model = MenuModel::new(vec![
            Row::item(1, "New window"),
            Row::header("Finder"),
            Row::item(2, "Minimise"),
            Row::Separator,
            Row::item(3, "Hide").disabled(),
            Row::submenu(
                "More",
                vec![
                    Row::item(10, "Alpha"),
                    Row::Separator,
                    Row::item(11, "Beta"),
                    Row::submenu("Gamma", vec![Row::item(20, "Deep")]),
                ],
            ),
            Row::item(4, "Quit"),
        ])
        .with_access_keys();
        Nav::new(model)
    }

    #[test]
    fn down_and_up_skip_what_cannot_be_selected_and_wrap() {
        let mut n = nav();
        assert_eq!(n.key(Key::Down), Out::Changed);
        assert_eq!(n.selected(0), Some(0));
        n.key(Key::Down);
        assert_eq!(n.selected(0), Some(2), "the header is skipped");
        n.key(Key::Down);
        assert_eq!(
            n.selected(0),
            Some(5),
            "the separator and the disabled row are skipped"
        );
        n.key(Key::Down);
        assert_eq!(n.selected(0), Some(6));
        n.key(Key::Down);
        assert_eq!(n.selected(0), Some(0), "wraps to the top");
        n.key(Key::Up);
        assert_eq!(n.selected(0), Some(6), "wraps to the bottom");
    }

    #[test]
    fn up_from_nothing_selects_the_last_row_and_home_and_end_jump() {
        let mut n = nav();
        n.key(Key::Up);
        assert_eq!(n.selected(0), Some(6));
        n.key(Key::Home);
        assert_eq!(n.selected(0), Some(0));
        assert_eq!(n.key(Key::Home), Out::Idle, "already there");
        n.key(Key::End);
        assert_eq!(n.selected(0), Some(6));
    }

    #[test]
    fn an_empty_or_disabled_menu_has_nothing_to_select() {
        let mut n = Nav::new(MenuModel::new(vec![
            Row::header("x"),
            Row::item(1, "a").disabled(),
        ]));
        assert_eq!(n.key(Key::Down), Out::Idle);
        assert_eq!(n.key(Key::Enter), Out::Idle);
        assert_eq!(n.key(Key::Escape), Out::Close);
    }

    #[test]
    fn enter_and_space_pick_the_selected_item() {
        let mut n = nav();
        n.key(Key::Down);
        assert_eq!(n.key(Key::Enter), Out::Pick(1));
        n.key(Key::Down);
        assert_eq!(n.key(Key::Space), Out::Pick(2));
        let mut none = nav();
        assert_eq!(none.key(Key::Enter), Out::Idle, "nothing selected");
    }

    #[test]
    fn right_opens_a_submenu_on_its_first_row_and_left_closes_it() {
        let mut n = nav();
        n.key(Key::End);
        n.key(Key::Up); // More
        assert_eq!(n.selected(0), Some(5));
        assert_eq!(n.key(Key::Right), Out::Changed);
        assert_eq!(n.depth(), 2);
        assert_eq!(n.selected(1), Some(0), "Alpha");
        // The keyboard now works on the submenu.
        n.key(Key::Down);
        assert_eq!(n.selected(1), Some(2), "Beta, past the separator");
        assert_eq!(n.key(Key::Left), Out::Changed);
        assert_eq!(
            (n.depth(), n.selected(0)),
            (1, Some(5)),
            "the opener stays selected"
        );
        assert_eq!(n.key(Key::Left), Out::Idle, "nothing to close on the root");
    }

    #[test]
    fn right_does_nothing_on_a_plain_item_or_a_disabled_submenu() {
        let mut n = nav();
        n.key(Key::Down);
        assert_eq!(n.key(Key::Right), Out::Idle);
        let mut d = Nav::new(MenuModel::new(vec![Row::submenu(
            "S",
            vec![Row::item(1, "x")],
        )
        .disabled()]));
        d.key(Key::Down);
        assert_eq!(
            d.selected(0),
            None,
            "a disabled submenu row is not selectable"
        );
        assert_eq!(d.key(Key::Right), Out::Idle);
    }

    #[test]
    fn enter_on_a_submenu_row_opens_it_instead_of_picking() {
        let mut n = nav();
        n.key(Key::End);
        n.key(Key::Up);
        assert_eq!(n.key(Key::Enter), Out::Changed);
        assert_eq!(n.depth(), 2);
        n.key(Key::End);
        assert_eq!(n.selected(1), Some(3), "Gamma");
        assert_eq!(n.key(Key::Right), Out::Changed);
        assert_eq!(n.depth(), 3);
        assert_eq!(n.key(Key::Enter), Out::Pick(20));
    }

    #[test]
    fn escape_closes_one_level_at_a_time_then_the_menu() {
        let mut n = nav();
        n.key(Key::End);
        n.key(Key::Up);
        n.key(Key::Right);
        n.key(Key::End);
        n.key(Key::Right);
        assert_eq!(n.depth(), 3);
        assert_eq!(n.key(Key::Escape), Out::Changed);
        assert_eq!(n.depth(), 2);
        assert_eq!(n.key(Key::Escape), Out::Changed);
        assert_eq!(n.depth(), 1);
        assert_eq!(n.key(Key::Escape), Out::Close);
    }

    #[test]
    fn access_keys_pick_one_match_and_cycle_several() {
        let mut n = nav();
        assert_eq!(n.char('n'), Out::Pick(1), "case does not matter");
        assert_eq!(n.char('Q'), Out::Pick(4));
        assert_eq!(n.char('z'), Out::Idle);
        // "Hide" is disabled: its key never matches.
        assert_eq!(n.char('h'), Out::Idle);
        // A submenu's key opens it.
        assert_eq!(
            n.char('o'),
            Out::Changed,
            "More: m is taken by Minimise, the o is its key"
        );
        assert_eq!(n.depth(), 2);
        assert_eq!(n.char('b'), Out::Pick(11));
    }

    #[test]
    fn two_rows_with_one_key_cycle_instead_of_picking() {
        let model = MenuModel::new(vec![
            Row::item(1, "Open").with_access_key('o'),
            Row::item(2, "Other").with_access_key('o'),
            Row::item(3, "Save").with_access_key('s'),
        ]);
        let mut n = Nav::new(model);
        assert_eq!(n.char('o'), Out::Changed);
        assert_eq!(n.selected(0), Some(0));
        assert_eq!(n.char('o'), Out::Changed);
        assert_eq!(n.selected(0), Some(1));
        assert_eq!(n.char('o'), Out::Changed);
        assert_eq!(n.selected(0), Some(0), "wraps");
        assert_eq!(n.char('s'), Out::Pick(3));
    }

    #[test]
    fn hover_selects_and_a_submenu_row_waits_for_the_delay() {
        let mut n = nav();
        assert_eq!(n.hover(0, Some(2)), Out::Changed);
        assert_eq!(n.hover(0, Some(2)), Out::Idle, "the same row again");
        assert_eq!(n.timer(), Timer::Keep, "a plain row arms nothing");
        assert_eq!(n.hover(0, Some(5)), Out::Changed);
        assert_eq!(n.pending(), Some(Pending { level: 0, row: 5 }));
        assert_eq!(n.timer(), Timer::Arm);
        assert_eq!(n.hover(0, Some(5)), Out::Idle);
        assert_eq!(
            n.timer(),
            Timer::Keep,
            "the same hover does not restart the timer"
        );
        assert_eq!(n.depth(), 1, "not open yet");
        assert_eq!(n.fire_pending(), Out::Changed);
        assert_eq!(n.depth(), 2);
        assert_eq!(n.selected(1), None, "the mouse way in selects nothing");
        assert_eq!(n.timer(), Timer::Keep, "the timer that fired is gone");
    }

    #[test]
    fn leaving_a_submenu_row_before_the_delay_cancels_it() {
        let mut n = nav();
        n.hover(0, Some(5));
        n.timer();
        n.hover(0, Some(6));
        assert_eq!(n.pending(), None);
        assert_eq!(n.timer(), Timer::Cancel);
        assert_eq!(n.fire_pending(), Out::Idle);
        assert_eq!(n.depth(), 1);
    }

    #[test]
    fn crossing_another_row_on_the_way_to_the_submenu_does_not_close_it() {
        let mut n = nav();
        n.hover(0, Some(5));
        n.fire_pending();
        assert_eq!(n.depth(), 2);
        // The pointer touches "Quit" for a moment: a close is pending, nothing has closed.
        n.hover(0, Some(6));
        assert_eq!(n.pending(), Some(Pending { level: 0, row: 6 }));
        assert_eq!(n.depth(), 2);
        // It reaches the submenu before the delay: the pending close is dropped, the opener is lit again.
        assert_eq!(n.hover(1, Some(0)), Out::Changed);
        assert_eq!(n.pending(), None);
        assert_eq!(
            (n.selected(0), n.selected(1), n.depth()),
            (Some(5), Some(0), 2)
        );
    }

    #[test]
    fn resting_on_another_row_closes_the_submenu_after_the_delay() {
        let mut n = nav();
        n.hover(0, Some(5));
        n.fire_pending();
        n.hover(0, Some(6));
        assert_eq!(n.fire_pending(), Out::Changed);
        assert_eq!(n.depth(), 1);
        assert_eq!(n.selected(0), Some(6));
    }

    #[test]
    fn hovering_a_deeper_submenu_row_opens_a_third_level() {
        let mut n = nav();
        n.hover(0, Some(5));
        n.fire_pending();
        n.hover(1, Some(3));
        assert_eq!(n.pending(), Some(Pending { level: 1, row: 3 }));
        n.fire_pending();
        assert_eq!(n.depth(), 3);
        assert_eq!(n.rows(2).len(), 1);
    }

    #[test]
    fn clicks_pick_items_open_submenus_and_ignore_the_rest() {
        let mut n = nav();
        assert_eq!(n.click(0, 0), Out::Pick(1));
        assert_eq!(n.click(0, 1), Out::Idle, "a header");
        assert_eq!(n.click(0, 3), Out::Idle, "a separator");
        assert_eq!(n.click(0, 4), Out::Idle, "a disabled row");
        assert_eq!(n.click(0, 99), Out::Idle);
        assert_eq!(n.click(3, 0), Out::Idle, "a level that is not open");
        assert_eq!(n.click(0, 5), Out::Changed);
        assert_eq!(n.depth(), 2);
        assert_eq!(n.click(0, 5), Out::Idle, "the submenu is open already");
        assert_eq!(n.depth(), 2);
        assert_eq!(n.click(1, 2), Out::Pick(11));
    }

    #[test]
    fn clicking_another_row_closes_an_open_submenu() {
        let mut n = nav();
        n.click(0, 5);
        assert_eq!(n.click(0, 6), Out::Pick(4));
        assert_eq!(n.depth(), 1);
    }

    #[test]
    fn the_pointer_leaving_the_menu_clears_the_deepest_selection() {
        let mut n = nav();
        n.hover(0, Some(2));
        assert_eq!(n.hover_none(), Out::Changed);
        assert_eq!(n.selected(0), None);
        assert_eq!(n.hover_none(), Out::Idle);
    }

    #[test]
    fn a_stale_hover_on_a_closed_level_is_ignored() {
        let mut n = nav();
        assert_eq!(n.hover(2, Some(0)), Out::Idle);
        assert_eq!(n.rows(2), &[] as &[Row]);
    }
}
