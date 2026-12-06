//! The dock's menus and labels while the Start menu is open (docs/shell-design.md 6.4, "Start position and z-order").
//!
//! Start sits in a z-order band above every topmost window, so a menu or a hover label of ours would be drawn behind it.
//! The rules (owner, 2026-12-05):
//!
//! * A right click on the dock while Start is the foreground window **closes Start first** (the shell's own
//!   `SC_TASKLIST` post, which toggles it), then opens the menu once Start has left the foreground. That is event driven:
//!   the foreground hook's `WM_APP_FOREGROUND` releases the menu; a one-shot timer ([`WAIT_MS`]) opens it anyway when
//!   the event does not come.
//! * The hover label is not shown while Start is open; a label that is shown goes when Start opens and comes back for
//!   the icon under the cursor when Start closes.
//!
//! This file is the pure part ([`Gate`]) and the one flag the label code reads ([`start_open`]); the OS calls are in
//! `dock::menus` and `app.rs`.

use std::sync::atomic::{AtomicBool, Ordering};

/// The longest a menu waits for Start to leave the foreground; after it the menu opens anyway and takes the foreground as
/// usual [U: tune on a desktop run; Start's close animation is about 150 to 200 ms].
pub const WAIT_MS: u32 = 300;

/// What the dock does with a menu request.
#[derive(Debug, PartialEq, Eq)]
pub enum Act<T> {
    /// Open the menu now.
    Open(T),
    /// Start is in front: the request is kept; close Start and arm the [`WAIT_MS`] timer.
    CloseAndWait,
    /// Start is in front and already being closed for an earlier request: the new request replaced it. No second close
    /// (the post is a toggle: a second one would open Start again).
    Wait,
}

/// The one menu request that waits for Start to leave. The latest request wins.
#[derive(Debug)]
pub struct Gate<T> {
    held: Option<T>,
}

impl<T> Default for Gate<T> {
    fn default() -> Self {
        Gate { held: None }
    }
}

impl<T> Gate<T> {
    /// A right click on the dock asked for `request`; `start_front`: Start is the foreground window.
    pub fn request(&mut self, request: T, start_front: bool) -> Act<T> {
        if !start_front {
            // Start is gone (or never was there): a request that waited is replaced by the newer one.
            self.held = None;
            return Act::Open(request);
        }
        let closing = self.held.replace(request).is_some();
        if closing {
            Act::Wait
        } else {
            Act::CloseAndWait
        }
    }

    /// The foreground changed; `start_front`: Start is the foreground window now. The waiting request, once Start left.
    pub fn foreground(&mut self, start_front: bool) -> Option<T> {
        if start_front {
            None
        } else {
            self.held.take()
        }
    }

    /// The [`WAIT_MS`] timer fired: the waiting request opens whatever the foreground is.
    pub fn timeout(&mut self) -> Option<T> {
        self.held.take()
    }

    /// A request is waiting.
    #[cfg(test)]
    fn waiting(&self) -> bool {
        self.held.is_some()
    }
}

/// Whether the hover label may show: the dock's label setting is on and Start is not open.
pub fn label_allowed(label_on: bool, start_open: bool) -> bool {
    label_on && !start_open
}

/// What a change of Start's state does to the label of a dock whose cursor is over `hover`.
#[derive(Debug, PartialEq, Eq)]
pub enum LabelStep {
    /// Nothing changes.
    Keep,
    /// Start opened: a shown label goes.
    Hide,
    /// Start closed: the label of the icon under the cursor comes back.
    Show(usize),
}

/// `was_open` to `open`, with the label `shown` now and the cursor over `hover`.
pub fn label_step(was_open: bool, open: bool, shown: bool, hover: Option<usize>) -> LabelStep {
    match (was_open, open) {
        (false, true) if shown => LabelStep::Hide,
        (true, false) => hover.map_or(LabelStep::Keep, LabelStep::Show),
        _ => LabelStep::Keep,
    }
}

/// Start was the foreground window at the last foreground event (UI thread writes, the dock's hover reads).
static START_OPEN: AtomicBool = AtomicBool::new(false);

/// Whether Start is open, as of the last foreground event.
pub fn start_open() -> bool {
    START_OPEN.load(Ordering::Relaxed)
}

/// Records Start's state; the previous one.
pub fn set_start_open(open: bool) -> bool {
    START_OPEN.swap(open, Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_not_in_front_opens_the_menu_at_once() {
        let mut g = Gate::default();
        assert_eq!(g.request(1, false), Act::Open(1));
        assert!(!g.waiting());
    }

    #[test]
    fn start_in_front_closes_it_first_and_opens_when_the_foreground_leaves_start() {
        let mut g = Gate::default();
        assert_eq!(g.request(1, true), Act::CloseAndWait);
        assert!(g.waiting());
        // Foreground events while Start is still in front change nothing.
        assert_eq!(g.foreground(true), None);
        assert!(g.waiting());
        assert_eq!(g.foreground(false), Some(1));
        assert!(!g.waiting());
        // The timer after that has nothing left to open.
        assert_eq!(g.timeout(), None);
    }

    #[test]
    fn the_timer_opens_the_menu_when_start_never_leaves_and_once_only() {
        let mut g = Gate::default();
        assert_eq!(g.request(7, true), Act::CloseAndWait);
        assert_eq!(g.timeout(), Some(7));
        assert_eq!(g.timeout(), None);
        assert_eq!(
            g.foreground(false),
            None,
            "the foreground event after the timeout does not open it twice"
        );
    }

    #[test]
    fn a_second_right_click_while_waiting_replaces_the_request_and_never_posts_a_second_close() {
        let mut g = Gate::default();
        assert_eq!(g.request(1, true), Act::CloseAndWait);
        assert_eq!(g.request(2, true), Act::Wait);
        assert_eq!(g.foreground(false), Some(2));
    }

    #[test]
    fn a_request_after_start_left_replaces_one_that_still_waited() {
        let mut g = Gate::default();
        assert_eq!(g.request(1, true), Act::CloseAndWait);
        assert_eq!(g.request(2, false), Act::Open(2));
        assert_eq!(g.timeout(), None, "the old request is gone");
    }

    #[test]
    fn the_label_needs_the_setting_and_a_closed_start() {
        assert!(label_allowed(true, false));
        assert!(!label_allowed(true, true));
        assert!(!label_allowed(false, false));
        assert!(!label_allowed(false, true));
    }

    #[test]
    fn a_shown_label_hides_when_start_opens_and_the_hovered_one_returns_when_it_closes() {
        assert_eq!(label_step(false, true, true, Some(2)), LabelStep::Hide);
        assert_eq!(
            label_step(false, true, false, Some(2)),
            LabelStep::Keep,
            "no label shown: nothing to hide"
        );
        assert_eq!(label_step(true, false, false, Some(2)), LabelStep::Show(2));
        assert_eq!(
            label_step(true, false, false, None),
            LabelStep::Keep,
            "the cursor is not on an icon"
        );
        assert_eq!(label_step(true, true, false, Some(2)), LabelStep::Keep);
        assert_eq!(label_step(false, false, true, Some(2)), LabelStep::Keep);
    }
}
