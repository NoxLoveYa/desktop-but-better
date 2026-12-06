//! The mouse over a panel of cards, for the window list and the Alt+Tab overlay: which press becomes a click, and how the
//! wheel scrolls. What a click does is the content's; the hit test is [`CardsLayout::hit`](super::CardsLayout::hit).

use super::select::Hit;

/// Wheel units of one notch.
pub const NOTCH: i32 = 120;

/// The button of a press or a release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Primary,
    Middle,
}

/// What a release on a card means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    /// Pick the window of this card.
    Pick(usize),
    /// Close the window of this card: its close glyph, or the middle button on it.
    Close(usize),
}

/// A button that went down on a card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Press {
    index: usize,
    close: bool,
    button: Button,
}

/// What is hovered at `hit`: the card, and whether the point is on its close glyph.
pub fn hover_of(hit: Option<Hit>) -> (Option<usize>, bool) {
    (hit.map(|h| h.index), hit.is_some_and(|h| h.close))
}

/// The press waiting for its release, and the wheel units not yet worth a row.
#[derive(Debug, Default)]
pub struct Pointer {
    pressed: Option<Press>,
    wheel: i32,
}

impl Pointer {
    /// `button` went down at `hit` (`None`: outside the cards).
    pub fn press(&mut self, hit: Option<Hit>, button: Button) {
        self.pressed = hit.map(|h| Press {
            index: h.index,
            close: h.close,
            button,
        });
    }

    /// `button` went up at `hit`: a click when it is on the card the press went down on, and on its glyph only when the
    /// press was. The primary button picks, or closes on the glyph; the middle button closes the card.
    pub fn release(&mut self, hit: Option<Hit>, button: Button) -> Option<Click> {
        let (down, up) = (self.pressed.take()?, hit?);
        if down.button != button || down.index != up.index {
            return None;
        }
        match button {
            Button::Middle => Some(Click::Close(up.index)),
            Button::Primary if down.close != up.close => None,
            Button::Primary if down.close => Some(Click::Close(up.index)),
            Button::Primary => Some(Click::Pick(up.index)),
        }
    }

    /// A press that waits (another button, the capture lost, the cards changed under it) is forgotten.
    pub fn cancel(&mut self) {
        self.pressed = None;
    }

    /// The wheel moved by `delta` units (positive: away from the user): the rows to scroll, negative up. A notch is a row;
    /// the units short of one stay for the next event, so a smooth wheel scrolls as far as a notched one.
    pub fn scroll_rows(&mut self, delta: i32) -> i32 {
        self.wheel += delta;
        let rows = -(self.wheel / NOTCH);
        self.wheel %= NOTCH;
        rows
    }
}

#[cfg(test)]
mod tests;
