//! The dock's menus and labels while the Start menu is open (docs/shell-design.md 6.4, "Start position and z-order").
//!
//! Start sits in a z-order band above every topmost window, so a menu or a hover label of ours would be drawn behind it.
//! The rules (owner, 2026-12-05):
//!
//! * A right click on the dock while Start is the foreground window **closes Start first** (the shell's own
//!   `SC_TASKLIST` post, which toggles it), then opens the menu once Start has left the foreground. That is event driven:
//!   the foreground hook's `WM_APP_FOREGROUND` releases the menu; a one-shot timer ([`WAIT_MS`]) opens it anyway when
//!   the event does not come.
//! * A left click on an icon that activates a window waits the same way (`dock::menus::activate`): an open Start holds
//!   the foreground and would refuse the raise.
//! * Only an **open** Start counts: a Start host that is closed and cloaked (Windows leaves it as the foreground window
//!   when the game it came from does not take the focus back) neither waits a click nor hides a label.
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

/// What a released hold leaves for the app's next turn of the loop: the foreground handler that released it does not run
/// it (the activation would nest inside the foreground read). The latest one wins, as for a menu.
#[derive(Debug)]
pub struct Queue<T> {
    next: Option<T>,
}

impl<T> Default for Queue<T> {
    fn default() -> Self {
        Queue { next: None }
    }
}

impl<T> Queue<T> {
    /// Keeps `item` for the next turn; the one that waited there is dropped.
    pub fn put(&mut self, item: T) {
        self.next = Some(item);
    }

    /// The queued item, once.
    pub fn take(&mut self) -> Option<T> {
        self.next.take()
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
mod tests;
