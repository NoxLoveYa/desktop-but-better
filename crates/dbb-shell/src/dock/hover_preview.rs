//! When the dock's hover preview opens and closes (docs/window-switching.md 2.4b), pure.
//!
//! The pointer resting on the icon of a running app opens the app's window cards above it after [`OPEN_MS`]. With a
//! preview open (or one that closed less than [`SWITCH_MS`] ago) the next running app's icon opens its preview at once.
//! The preview closes [`GRACE_MS`] after the pointer left both the icon and the preview; the grace is what lets the
//! pointer cross the gap between them. A click, a menu, a drag, the dock going away, Esc and a display change close it
//! at once.
//!
//! The machine holds no clock and no window: every call takes `now`, and the answer is what the caller does
//! ([`Action`]). It wants **one** timer, at [`Machine::deadline`], and none at rest (nothing pending, nothing open, or an
//! open preview the pointer is on).

use std::time::{Duration, Instant};

/// How long the pointer rests on an icon before its preview opens.
pub const OPEN_MS: u64 = 400;
/// How long the pointer may be off both the icon and the preview before the preview closes.
pub const GRACE_MS: u64 = 300;
/// A preview that closed this recently lets the next icon open its preview at once.
pub const SWITCH_MS: u64 = 300;

/// An icon of a dock: its bar window and the hash of its item (`Item::hash`, stable while the items change).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Icon {
    pub bar: isize,
    pub hash: u64,
}

/// What the caller does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Ask for the preview of this icon, replacing the one that is open.
    Open(Icon),
    /// Close the preview.
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Idle,
    /// The pointer rests on `icon`; its preview opens at `due`.
    Waiting {
        icon: Icon,
        due: Instant,
    },
    /// The preview of `icon` is open (or asked for). `grace`: when it closes if the pointer is on neither.
    Open {
        icon: Icon,
        over_icon: bool,
        over_preview: bool,
        grace: Option<Instant>,
    },
}

/// The hover preview's rules.
#[derive(Clone, Copy, Debug)]
pub struct Machine {
    state: State,
    /// When the last preview closed (the window for opening the next one at once).
    closed_at: Option<Instant>,
}

impl Default for Machine {
    fn default() -> Self {
        Self::new()
    }
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

impl Machine {
    pub const fn new() -> Self {
        Self {
            state: State::Idle,
            closed_at: None,
        }
    }

    /// The icon under the pointer that has a preview to show (`None`: the pointer is on no such icon, or left the dock).
    pub fn hover(&mut self, now: Instant, target: Option<Icon>) -> Option<Action> {
        match (self.state, target) {
            (State::Idle, None) => None,
            (State::Idle, Some(icon)) => {
                if self.recently_closed(now) {
                    Some(self.open(icon))
                } else {
                    self.state = State::Waiting {
                        icon,
                        due: now + ms(OPEN_MS),
                    };
                    None
                }
            }
            (State::Waiting { icon, .. }, Some(next)) if icon == next => None,
            (State::Waiting { .. }, Some(next)) => {
                self.state = State::Waiting {
                    icon: next,
                    due: now + ms(OPEN_MS),
                };
                None
            }
            (State::Waiting { .. }, None) => {
                self.state = State::Idle;
                None
            }
            (State::Open { icon, .. }, Some(next)) if icon != next => Some(self.open(next)),
            (State::Open { icon, .. }, Some(_)) => {
                self.state = State::Open {
                    icon,
                    over_icon: true,
                    over_preview: false,
                    grace: None,
                };
                None
            }
            (State::Open { .. }, None) => {
                self.set_over(now, Some(false), None);
                None
            }
        }
    }

    /// The pointer came onto the open preview.
    pub fn preview_entered(&mut self, now: Instant) {
        self.set_over(now, None, Some(true));
    }

    /// The pointer left the open preview.
    pub fn preview_left(&mut self, now: Instant) {
        self.set_over(now, None, Some(false));
    }

    /// A click, a menu, a drag, the dock hiding, Esc or a display change: everything is over at once. `Close` when a
    /// preview was open (or asked for).
    pub fn close(&mut self, now: Instant) -> Option<Action> {
        let was_open = matches!(self.state, State::Open { .. });
        self.state = State::Idle;
        if was_open {
            self.closed_at = Some(now);
            Some(Action::Close)
        } else {
            None
        }
    }

    /// The preview closed on its own (a pick, the last window gone): nothing is left to close.
    pub fn closed_by_preview(&mut self, now: Instant) {
        if matches!(self.state, State::Open { .. }) {
            self.state = State::Idle;
            self.closed_at = Some(now);
        }
    }

    /// The preview that was asked for could not be shown (its windows were gone): nothing was on screen.
    pub fn failed(&mut self) {
        if matches!(self.state, State::Open { .. }) {
            self.state = State::Idle;
        }
    }

    /// The timer ran out (`now` may be a few milliseconds past the deadline: the caller adds the timer's slack).
    pub fn timer(&mut self, now: Instant) -> Option<Action> {
        match self.state {
            State::Waiting { icon, due } if due <= now => Some(self.open(icon)),
            State::Open {
                over_icon: false,
                over_preview: false,
                grace: Some(at),
                ..
            } if at <= now => self.close(now),
            _ => None,
        }
    }

    /// When the timer must fire next; `None` at rest.
    pub fn deadline(&self) -> Option<Instant> {
        match self.state {
            State::Waiting { due, .. } => Some(due),
            State::Open { grace, .. } => grace,
            State::Idle => None,
        }
    }

    /// A preview is open (or asked for).
    #[cfg(test)]
    pub fn is_open(&self) -> bool {
        matches!(self.state, State::Open { .. })
    }

    /// The icon whose preview is open (or asked for): its name label stays hidden.
    pub fn open_icon(&self) -> Option<Icon> {
        match self.state {
            State::Open { icon, .. } => Some(icon),
            _ => None,
        }
    }

    /// Esc is wanted as a hot key: only while the pointer is on the open preview, which never has the keyboard.
    pub fn wants_esc(&self) -> bool {
        matches!(
            self.state,
            State::Open {
                over_preview: true,
                ..
            }
        )
    }

    fn recently_closed(&self, now: Instant) -> bool {
        self.closed_at
            .is_some_and(|at| now.saturating_duration_since(at) < ms(SWITCH_MS))
    }

    fn open(&mut self, icon: Icon) -> Action {
        self.state = State::Open {
            icon,
            over_icon: true,
            over_preview: false,
            grace: None,
        };
        Action::Open(icon)
    }

    /// Sets where the pointer is (`None`: unchanged). The grace starts when it is on neither and is not running yet; it
    /// is cancelled as soon as the pointer is on either.
    fn set_over(&mut self, now: Instant, icon: Option<bool>, preview: Option<bool>) {
        let State::Open {
            icon: shown,
            over_icon,
            over_preview,
            grace,
        } = self.state
        else {
            return;
        };
        let over_icon = icon.unwrap_or(over_icon);
        let over_preview = preview.unwrap_or(over_preview);
        let grace = if over_icon || over_preview {
            None
        } else {
            grace.or(Some(now + ms(GRACE_MS)))
        };
        self.state = State::Open {
            icon: shown,
            over_icon,
            over_preview,
            grace,
        };
    }
}

/// The icon a pointer on `icon` offers a preview for: `enabled` is `dock.hover_previews`, `windows` the number of its
/// live windows (the click path's probe), `busy` a drag or another gesture on the dock. Nothing when the setting is off.
pub fn target(enabled: bool, icon: Icon, windows: usize, busy: bool) -> Option<Icon> {
    (enabled && !busy && windows >= 1).then_some(icon)
}

/// The name label of `item` shows: not while that very icon's preview is open (the preview has the titles).
pub fn label_shown(open: Option<Icon>, bar: isize, item_hash: u64) -> bool {
    open != Some(Icon {
        bar,
        hash: item_hash,
    })
}

#[cfg(test)]
mod tests;
