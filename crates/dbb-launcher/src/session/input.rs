//! Typed text, keys and the mouse into the field, the selection and the menus (§8.3).

use crate::field::EditKey;
use crate::intent::Intent;
use crate::layout;
use crate::nav::{EscResult, Move};
use crate::view::Focus;

use super::{Outcome, Session, CLICK_CONFIRM_MS, CONFIRM_MARGIN_MS, CONFIRM_MAX_MS};

pub(super) const VK_BACK: u32 = 0x08;
pub(super) const VK_TAB: u32 = 0x09;
pub(super) const VK_RETURN: u32 = 0x0D;
pub(super) const VK_ESCAPE: u32 = 0x1B;
pub(super) const VK_PRIOR: u32 = 0x21;
pub(super) const VK_NEXT: u32 = 0x22;
pub(super) const VK_END: u32 = 0x23;
pub(super) const VK_HOME: u32 = 0x24;
pub(super) const VK_LEFT: u32 = 0x25;
pub(super) const VK_UP: u32 = 0x26;
pub(super) const VK_RIGHT: u32 = 0x27;
pub(super) const VK_DOWN: u32 = 0x28;
pub(super) const VK_DELETE: u32 = 0x2E;
pub(super) const VK_A: u32 = 0x41;
pub(super) const VK_C: u32 = 0x43;
pub(super) const VK_W: u32 = 0x57;
pub(super) const VK_X: u32 = 0x58;
pub(super) const VK_APPS: u32 = 0x5D;
pub(super) const VK_F10: u32 = 0x79;

/// Shift, Control and Alt on their own are not keys of ours: they end no arming and edit nothing.
fn is_modifier(vk: u32) -> bool {
    matches!(vk, 0x10..=0x12 | 0xA0..=0xA5)
}

impl Session {
    /// Typed or pasted text, `raw` as the user wrote it. `decompose` is `nls::decompose` of one character (called at
    /// most once per distinct character of the query; the query folds from the characters' decompositions). More than
    /// one character counts as a paste (line breaks become spaces, 256 characters at most); one character is typed.
    /// The selection goes to the top hit, and the files request is due `FILES_DEBOUNCE_MS` after `now_ms`. A typed
    /// control character (the `WM_CHAR` that follows an Enter, a Tab or a Backspace) is nothing: it returns before it
    /// ends an arming or closes a menu.
    pub fn text(&mut self, raw: &str, decompose: &dyn Fn(char) -> String, now_ms: u64) -> Outcome {
        if raw.chars().nth(1).is_none() && raw.chars().all(char::is_control) {
            return Outcome::default();
        }
        self.run(|s, _| {
            s.at(now_ms);
            s.ignore_enter = false;
            s.transient = None;
            s.nav.disarm();
            s.close_menu();
            let before = s.field.text().to_owned();
            if raw.chars().nth(1).is_some() {
                s.field.paste(raw);
            } else {
                s.field.insert(raw);
            }
            s.decomp.learn(s.field.text(), decompose);
            if s.field.text() != before {
                s.query_changed();
            }
        })
    }

    /// A key down. `vk` is the Windows virtual-key code; `repeat` is bit 30 of `WM_KEYDOWN`'s `lParam` (the key was
    /// already down). A repeated Enter or Esc is ignored entirely: holding Enter never arms, acts or forces, and a
    /// held Esc clears the query but does not close the panel. Ctrl+V is the shell's (it reads the clipboard on a
    /// worker and calls [`Session::text`]); every other key of §8.3 is handled here.
    pub fn key(&mut self, vk: u32, ctrl: bool, shift: bool, repeat: bool, now_ms: u64) -> Outcome {
        self.run(|s, o| {
            if repeat && (vk == VK_RETURN || vk == VK_ESCAPE) {
                return;
            }
            s.at(now_ms);
            if is_modifier(vk) {
                return;
            }
            s.transient = None;
            if vk != VK_RETURN {
                s.ignore_enter = false;
            }
            if s.view.menu.is_some() {
                s.menu_key(vk, o);
            } else if vk == VK_RETURN {
                s.enter_key(ctrl, shift, now_ms, o);
            } else {
                s.nav.disarm();
                s.plain_key(vk, ctrl, shift, o);
            }
        })
    }

    fn plain_key(&mut self, vk: u32, ctrl: bool, shift: bool, o: &mut Outcome) {
        match vk {
            VK_ESCAPE => match self.nav.esc(self.field.is_empty()) {
                EscResult::ClearQuery => {
                    self.field.clear();
                    self.query_changed();
                }
                EscResult::Close => o.close = true,
            },
            VK_UP => self.step(Move::Up),
            VK_DOWN => self.step(Move::Down),
            VK_PRIOR => self.step(Move::PageUp),
            VK_NEXT => self.step(Move::PageDown),
            VK_TAB if !shift && self.tab_complete() => {}
            VK_TAB => self.step(Move::Tab { back: shift }),
            VK_W if ctrl => self.close_selected_window(o),
            VK_LEFT if self.nav.arrows_move_selection() => self.step(Move::Left),
            VK_RIGHT if self.nav.arrows_move_selection() => self.step(Move::Right),
            VK_LEFT => self.edit(EditKey::Left {
                word: ctrl,
                extend: shift,
            }),
            VK_RIGHT => self.edit(EditKey::Right {
                word: ctrl,
                extend: shift,
            }),
            VK_HOME | VK_END => self.home_end(vk == VK_END, shift),
            VK_BACK => self.edit(EditKey::Backspace { word: ctrl }),
            VK_DELETE => self.edit(EditKey::Delete { word: ctrl }),
            VK_A if ctrl => self.field.select_all(),
            VK_C if ctrl => self.copy_selection(o),
            VK_X if ctrl && !self.field.selected().is_empty() => {
                self.copy_selection(o);
                self.edit(EditKey::Backspace { word: false });
            }
            VK_APPS => self.open_menu_for_selection(),
            VK_F10 if shift => self.open_menu_for_selection(),
            _ => {}
        }
    }

    /// Home and End: the selection moves with an empty query or on tiles and footer items; in a query they belong to
    /// the caret.
    fn home_end(&mut self, end: bool, shift: bool) {
        if self.field.is_empty() || self.nav.arrows_move_selection() {
            self.step(if end { Move::End } else { Move::Home });
        } else if end {
            self.edit(EditKey::End { extend: shift });
        } else {
            self.edit(EditKey::Home { extend: shift });
        }
    }

    fn step(&mut self, m: Move) {
        let page = self.page();
        self.nav.step(m, &self.rows, self.pins.len(), page);
    }

    /// A field edit; a changed text is a new query.
    fn edit(&mut self, k: EditKey) {
        let before = self.field.text().to_owned();
        self.field.key(k);
        if self.field.text() != before {
            self.query_changed();
        }
    }

    fn copy_selection(&self, o: &mut Outcome) {
        let text = self.field.selected();
        if !text.is_empty() {
            o.intents.push(Intent::Copy {
                text: text.to_owned(),
            });
        }
    }

    /// Whether `f` names something on screen now.
    fn exists(&self, f: Focus) -> bool {
        match f {
            Focus::Row(i) => i < self.rows.len(),
            Focus::Tile(i) => {
                self.field.is_empty() && i < self.pins.len().min(crate::nav::GRID_MAX)
            }
            Focus::Field | Focus::Footer(_) => true,
        }
    }

    /// The mouse moved onto `f` (`layout::hit`): the selection follows. The field and nothing do not move it.
    pub fn hover(&mut self, f: Option<Focus>) -> Outcome {
        let moves = f.is_some_and(|f| {
            f != Focus::Field
                && self.exists(f)
                && self.view.menu.is_none()
                && self.view.focus != Some(f)
        });
        match f {
            // The mouse moves all the time: a move that changes nothing returns before `run` copies the view.
            // The user moved the selection on purpose: the Enter ignored after a lost armed row has done its job.
            Some(f) if moves => self.run(|s, _| {
                s.ignore_enter = false;
                s.nav.select(f);
            }),
            _ => Outcome::default(),
        }
    }

    /// A mouse click on `f`. Left opens it (a power row arms first, like Enter; a second click acts only after the
    /// confirm delay, so a double-click only arms), right opens its menu. A click with a menu
    /// open closes the menu and does nothing else.
    pub fn click(&mut self, f: Focus, right: bool, now_ms: u64) -> Outcome {
        self.run(|s, o| {
            s.at(now_ms);
            s.ignore_enter = false;
            s.transient = None;
            if s.view.menu.take().is_some() || !s.exists(f) {
                return;
            }
            s.nav.select(f);
            if right {
                s.open_menu(f);
            } else if f != Focus::Field && !s.confirms_too_soon(f, now_ms) {
                s.activate(now_ms, o);
            }
        })
    }

    /// How long after the arming a second click or Enter may act: `CLICK_CONFIRM_MS`, or the user's double-click time
    /// plus 100 ms when that is longer, and never more than `CONFIRM_MAX_MS` (inside the arming window).
    fn confirm_ms(&self) -> u64 {
        CLICK_CONFIRM_MS
            .max(u64::from(self.double_click_ms) + CONFIRM_MARGIN_MS)
            .min(CONFIRM_MAX_MS)
    }

    /// Whether a click or Enter on `f` would confirm the armed row too soon: it came less than the confirm delay
    /// after the arming.
    pub(super) fn confirms_too_soon(&self, f: Focus, now_ms: u64) -> bool {
        let Focus::Row(i) = f else {
            return false;
        };
        self.nav.armed_row(&self.rows) == Some(i)
            && self
                .armed_at
                .is_some_and(|at| now_ms < at.saturating_add(self.confirm_ms()))
    }

    /// The wheel: scrolls the rows by `rows` (positive: down). The selection stays.
    pub fn scroll(&mut self, rows: i32) -> Outcome {
        self.run(|s, _| {
            let Some((work, dpi)) = s.viewport else {
                return;
            };
            let max = layout::max_first_row(&s.view, work, dpi);
            let moved = s.first_row.saturating_add_signed(rows as isize);
            s.first_row = moved.min(max);
        })
    }

    /// A pin was dragged from slot `from` to slot `to`: the grid reorders at once and the shell is asked to write it.
    pub fn move_pin(&mut self, from: usize, to: usize) -> Outcome {
        self.run(|s, o| {
            let n = s.pins.len().min(crate::nav::GRID_MAX);
            if from == to || from >= n || to >= n {
                return;
            }
            let tile = s.pins.remove(from);
            s.pins.insert(to, tile);
            s.nav.select(Focus::Tile(to));
            o.intents.push(Intent::MovePin { from, to });
        })
    }
}
