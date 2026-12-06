//! The state of one Alt+Tab session (`docs/window-switching.md` 3.1, 3.5, 3.7): which window is selected and what an
//! input does to it. Pure: windows are handles, nothing here calls Windows. The overlay turns events into [`Input`] and
//! carries out the [`Outcome`].
//!
//! The view's scrolling belongs to the card layout (`window_cards::CardsLayout`); the session only needs the number of
//! columns for Up and Down ([`Session::set_cols`]).

use super::keys::{
    STALE_MS, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT, VK_TAB,
    VK_UP, VK_W,
};
use crate::apps::Hwnd;
use crate::window_cards::{step, Move};

/// What happens to a session's `Open` post when the UI gets to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opening {
    /// The post is older than [`STALE_MS`]: the hook gave up on it already. Acknowledged, nothing shown.
    Stale,
    /// There is no window to switch to: no overlay, the session ends at once.
    Empty,
    /// Show the switcher.
    Go,
}

/// Whether an `Open` that is `age_ms` old (its tick against the clock now) is too old to act on.
pub fn is_stale(age_ms: u32) -> bool {
    age_ms > STALE_MS
}

/// What the UI does with an `Open` post: `age_ms` old, `windows` in the list.
pub fn admit(age_ms: u32, windows: usize) -> Opening {
    if is_stale(age_ms) {
        Opening::Stale
    } else if windows == 0 {
        Opening::Empty
    } else {
        Opening::Go
    }
}

/// The card selected when a session opens: the most recent window that is not the one in front (the second entry, the
/// list being most recent first), the first when the front window is not in the list, the last for Shift+Tab. A list of
/// one has only itself.
pub fn initial_selection(entries: &[Hwnd], front: Hwnd, reverse: bool) -> usize {
    if entries.len() < 2 {
        0
    } else if reverse {
        entries.len() - 1
    } else if front != 0 && entries.contains(&front) {
        entries.iter().position(|h| *h != front).unwrap_or(0)
    } else {
        0
    }
}

/// One thing that happened to the session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    /// Tab (or Right): the next card, wrapping.
    Next,
    /// Shift+Tab (or Left): the previous card, wrapping.
    Prev,
    /// A key of the session: Esc, Enter, an arrow, Home, End, Delete, W, Tab (as [`Input::Next`]).
    Key(u32),
    /// The pointer is over card `i`: the selection moves there.
    Hover(usize),
    /// A click on card `i`: switch to it at once.
    Click(usize),
    /// A click on the close glyph of card `i`, or a middle click on the card.
    CloseClick(usize),
    /// The 120 ms delay ended: the glass shows.
    Timer,
    /// Alt went up (from the hook, or from the window when the hook is gone): switch to the selected window.
    Commit,
    /// The list of windows changed.
    ListChanged(Vec<Hwnd>),
}

/// What the overlay must do about an input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    /// Something visible changed: the selection, the cards.
    Redraw,
    /// The glass appears now.
    Show,
    /// Switch to this window and close; the session is over.
    Activate(Hwnd),
    /// Ask this window to close (`WM_CLOSE`); its card goes when the window does.
    Close(Hwnd),
    /// Close without switching; the session is over.
    Cancel,
}

/// The windows, the selection and whether the glass shows.
#[derive(Clone, Debug)]
pub struct Session {
    entries: Vec<Hwnd>,
    selected: usize,
    cols: usize,
    shown: bool,
    /// An `Activate` or `Cancel` was given: every later input does nothing (a `Commit` from the hook and an Alt up from
    /// the window end one session once).
    done: bool,
    /// The window that had the foreground when the session opened (its root owner), `0` for none.
    origin_front: Hwnd,
}

impl Session {
    /// A session over `entries` (most recent first), with the first selection per [`initial_selection`]. `None` for an
    /// empty list: there is nothing to switch to.
    pub fn open(entries: Vec<Hwnd>, front: Hwnd, reverse: bool) -> Option<Session> {
        if entries.is_empty() {
            return None;
        }
        let selected = initial_selection(&entries, front, reverse);
        Some(Session {
            entries,
            selected,
            cols: 1,
            shown: false,
            done: false,
            origin_front: front,
        })
    }

    /// The columns of the card layout, for Up and Down.
    pub fn set_cols(&mut self, cols: usize) {
        self.cols = cols.max(1);
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn selected_hwnd(&self) -> Hwnd {
        self.entries[self.selected]
    }

    /// The glass is on the screen (it is not for the first 120 ms).
    pub fn shown(&self) -> bool {
        self.shown
    }

    #[cfg(test)]
    pub fn is_done(&self) -> bool {
        self.done
    }

    /// The window that had the foreground when the session opened.
    pub fn origin_front(&self) -> Hwnd {
        self.origin_front
    }

    /// Applies one input.
    pub fn apply(&mut self, input: Input) -> Outcome {
        if self.done {
            return Outcome::Nothing;
        }
        match input {
            Input::Next => self.go(Move::Next),
            Input::Prev => self.go(Move::Prev),
            Input::Key(vk) => self.key(vk),
            Input::Hover(i) => self.select(i),
            Input::Click(i) => match self.entries.get(i) {
                Some(&h) => self.activate(h),
                None => Outcome::Nothing,
            },
            Input::CloseClick(i) => self
                .entries
                .get(i)
                .map_or(Outcome::Nothing, |&h| Outcome::Close(h)),
            Input::Timer => self.show(),
            Input::Commit => self.activate(self.selected_hwnd()),
            Input::ListChanged(list) => self.relist(list),
        }
    }

    fn key(&mut self, vk: u32) -> Outcome {
        match vk {
            VK_ESCAPE => self.cancel(),
            VK_RETURN => self.activate(self.selected_hwnd()),
            VK_DELETE | VK_W => Outcome::Close(self.selected_hwnd()),
            VK_TAB | VK_RIGHT => self.go(Move::Next),
            VK_LEFT => self.go(Move::Prev),
            VK_UP => self.go(Move::Up),
            VK_DOWN => self.go(Move::Down),
            VK_HOME => self.go(Move::Home),
            VK_END => self.go(Move::End),
            _ => Outcome::Nothing,
        }
    }

    fn go(&mut self, mv: Move) -> Outcome {
        let to = step(self.selected, self.entries.len(), self.cols, mv);
        self.select(to)
    }

    fn select(&mut self, to: usize) -> Outcome {
        if to >= self.entries.len() || to == self.selected {
            return Outcome::Nothing;
        }
        self.selected = to;
        Outcome::Redraw
    }

    fn show(&mut self) -> Outcome {
        if self.shown {
            return Outcome::Nothing;
        }
        self.shown = true;
        Outcome::Show
    }

    fn activate(&mut self, hwnd: Hwnd) -> Outcome {
        self.done = true;
        Outcome::Activate(hwnd)
    }

    fn cancel(&mut self) -> Outcome {
        self.done = true;
        Outcome::Cancel
    }

    /// The list of windows is `list` now: the selection stays on the same window, else on the same place (the window that
    /// took the slot of a window that went), kept inside the list. An empty list ends the session.
    fn relist(&mut self, list: Vec<Hwnd>) -> Outcome {
        if list.is_empty() {
            return self.cancel();
        }
        if list == self.entries {
            return Outcome::Nothing;
        }
        let current = self.selected_hwnd();
        self.selected = list
            .iter()
            .position(|h| *h == current)
            .unwrap_or_else(|| self.selected.min(list.len() - 1));
        self.entries = list;
        Outcome::Redraw
    }
}

#[cfg(test)]
mod tests;
