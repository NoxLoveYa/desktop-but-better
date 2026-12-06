//! The hover mode of the window list (docs/window-switching.md 2.4b): what the content tells the dock, the number of the
//! preview that is open, and the pointer tracking that turns moves into "entered" and "left".
//!
//! The preview is a pinned popup that never activates, so the dock cannot ask it anything: it only **hears** from it.
//! The content posts a [`Signal`] to the app window (`dock::wm::PREVIEW`) when the pointer enters or leaves the glass and
//! when the preview closed by itself (a pick, the last window gone, a close it did not ask for).

use std::cell::Cell;

/// The pin id of the hover preview: the pinned list holds one at a time, and the dock closes it by this name.
pub const ID: &str = "window-preview";

/// What the preview tells the dock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    /// The pointer came onto the preview.
    Entered,
    /// The pointer left it.
    Left,
    /// The preview is closed (by the dock, a pick, or its windows going).
    Closed,
}

impl Signal {
    /// The `wParam` of the message.
    pub fn code(self) -> usize {
        match self {
            Signal::Entered => 1,
            Signal::Left => 2,
            Signal::Closed => 3,
        }
    }

    pub fn from_code(code: usize) -> Option<Self> {
        match code {
            1 => Some(Signal::Entered),
            2 => Some(Signal::Left),
            3 => Some(Signal::Closed),
            _ => None,
        }
    }
}

/// Posts `signal` to the app window, where the dock takes it. Never from a place that cannot wait for the app: it is a
/// post.
pub(super) fn post(signal: Signal) {
    crate::msgs::post(crate::dock::wm::PREVIEW, signal.code(), 0);
}

thread_local! {
    /// The number (`snapshot::set_open`) of the preview that is open, 0 for none: a preview that another one replaced
    /// must not report a close that is not the dock's.
    static CURRENT: Cell<u64> = const { Cell::new(0) };
}

/// The preview `number` is the one that is open now.
pub(super) fn set_current(number: u64) {
    CURRENT.set(number);
}

/// The preview `number` closed: `true` when it was the current one (and nothing is current any more).
pub(super) fn take_current(number: u64) -> bool {
    if CURRENT.get() == number && number != 0 {
        CURRENT.set(0);
        true
    } else {
        false
    }
}

/// Whether the pointer is on the glass, from the moves the content gets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Inside(bool);

impl Inside {
    /// The pointer moved; `inside`: it is on the glass. The signal when that changed.
    pub(super) fn moved(&mut self, inside: bool) -> Option<Signal> {
        if self.0 == inside {
            return None;
        }
        self.0 = inside;
        Some(if inside {
            Signal::Entered
        } else {
            Signal::Left
        })
    }
}

#[cfg(test)]
mod tests;
