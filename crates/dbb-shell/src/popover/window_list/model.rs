//! The cards of the dock's window list as data (docs/window-switching.md 2.4), pure: which window each card is, which
//! one is selected, what picking a card does, and how the list follows the app's windows while it is open.

use crate::apps::Hwnd;

/// One window of the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub hwnd: Hwnd,
    /// The title as it was when the list opened (a new window brings its own).
    pub title: String,
    pub minimized: bool,
}

/// What picking a card does to its window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// Bring it to the front, restoring it when it is minimised.
    Activate(Hwnd),
    /// It is the window that was in front and is not minimised: minimise it.
    Minimize(Hwnd),
}

/// The cards in the order they were first shown, the selection and the window that was in front at the click.
#[derive(Clone, Debug, Default)]
pub struct List {
    cards: Vec<Card>,
    front: Option<Hwnd>,
    selected: usize,
}

impl List {
    /// The selection starts on the window in front, else on the first card (the most recent window).
    pub fn new(cards: Vec<Card>, front: Option<Hwnd>) -> Self {
        let selected = front
            .and_then(|f| cards.iter().position(|c| c.hwnd == f))
            .unwrap_or(0);
        Self {
            cards,
            front,
            selected,
        }
    }

    pub fn cards(&self) -> &[Card] {
        &self.cards
    }

    pub fn len(&self) -> usize {
        self.cards.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cards.is_empty()
    }

    /// The selected card's index (0 for an empty list).
    pub fn selected(&self) -> usize {
        self.selected.min(self.cards.len().saturating_sub(1))
    }

    /// The selected window.
    pub fn selected_hwnd(&self) -> Option<Hwnd> {
        self.cards.get(self.selected()).map(|c| c.hwnd)
    }

    /// Selects card `index` (clamped to the cards).
    pub fn select(&mut self, index: usize) {
        self.selected = index.min(self.cards.len().saturating_sub(1));
    }

    pub fn hwnd(&self, index: usize) -> Option<Hwnd> {
        self.cards.get(index).map(|c| c.hwnd)
    }

    /// What picking card `index` does: the window that was in front, still not minimised (`minimized` reads it now),
    /// goes down; any other window comes up.
    pub fn pick(&self, index: usize, minimized: impl Fn(Hwnd) -> bool) -> Option<Pick> {
        let hwnd = self.hwnd(index)?;
        Some(if self.front == Some(hwnd) && !minimized(hwnd) {
            Pick::Minimize(hwnd)
        } else {
            Pick::Activate(hwnd)
        })
    }

    /// The app's windows are `now` (`(window, minimised)`, most recent first). The cards of windows that are gone are
    /// dropped, the others keep their place and their title, the minimised flag follows, and a window that is new goes at
    /// the end with the title `title_of` reads. The selection stays on its window; when that one is gone it goes to the
    /// card now at the same place (the last one at most). Returns whether anything changed.
    pub fn update(&mut self, now: &[(Hwnd, bool)], title_of: impl Fn(Hwnd) -> String) -> bool {
        let selected = self.selected_hwnd();
        let before = self.cards.clone();
        self.cards.retain(|c| now.iter().any(|(h, _)| *h == c.hwnd));
        for card in &mut self.cards {
            card.minimized = now.iter().any(|(h, m)| *h == card.hwnd && *m);
        }
        for &(hwnd, minimized) in now {
            if !self.cards.iter().any(|c| c.hwnd == hwnd) {
                self.cards.push(Card {
                    hwnd,
                    title: title_of(hwnd),
                    minimized,
                });
            }
        }
        if self
            .front
            .is_some_and(|f| !self.cards.iter().any(|c| c.hwnd == f))
        {
            self.front = None;
        }
        let at = selected.and_then(|s| self.cards.iter().position(|c| c.hwnd == s));
        self.selected = at
            .unwrap_or_else(|| self.selected())
            .min(self.cards.len().saturating_sub(1));
        self.cards != before
    }
}

#[cfg(test)]
mod tests;
