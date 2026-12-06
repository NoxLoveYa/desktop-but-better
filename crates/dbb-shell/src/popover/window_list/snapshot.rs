//! What the dock hands the window list (docs/window-switching.md 2.4): the app's windows as they were at the click, kept
//! until the app window opens the popover, and the later changes of the app's windows while it is open.
//!
//! The popover is **asked for** like every other (`popover::submit`): the dock keeps a [`Snapshot`] here and
//! posts the request; the app's turn of the loop makes the content from it. While the list is open the app calls
//! [`update`] on every apps delta of the dock; the content takes the app's new windows on `external_changed`.

use std::cell::{Cell, RefCell};

use super::model::Card;
use crate::apps::launch::Target;
use crate::apps::{click::LiveWindow, identity, AppId, AppInfo, Hwnd, Model};
use crate::popover::{Anchor, Request};
use crate::popup;

/// The app of a dock icon and its live windows at the click, most recent first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// The icon's name: the title of a window that has none.
    pub name: String,
    pub app: Option<AppId>,
    /// What draws the app's icon on the cards.
    pub target: Option<Target>,
    pub windows: Vec<Card>,
    /// The window that was in front at the click (its card is selected, and picking it minimises it).
    pub front: Option<Hwnd>,
}

impl Snapshot {
    /// The snapshot of `windows` (probed at the click), with their titles read now.
    pub fn new(
        name: &str,
        app: AppId,
        target: Option<Target>,
        windows: &[LiveWindow],
        front: Option<Hwnd>,
    ) -> Self {
        Self::with_titles(name, app, target, windows, front, identity::title)
    }

    /// [`Snapshot::new`] with the title reader given (a window without a title is shown under `name`).
    pub fn with_titles(
        name: &str,
        app: AppId,
        target: Option<Target>,
        windows: &[LiveWindow],
        front: Option<Hwnd>,
        title_of: impl Fn(Hwnd) -> String,
    ) -> Self {
        Self {
            name: name.to_owned(),
            app: Some(app),
            target,
            windows: windows
                .iter()
                .map(|w| Card {
                    hwnd: w.hwnd,
                    title: title_or(title_of(w.hwnd), name),
                    minimized: w.minimized,
                })
                .collect(),
            front,
        }
    }
}

/// `title` without the blanks around it, or `name` when nothing is left.
pub fn title_or(title: String, name: &str) -> String {
    let t = title.trim();
    if t.is_empty() {
        name.to_owned()
    } else {
        t.to_owned()
    }
}

thread_local! {
    /// The snapshot of the list that was asked for last (kept while it is open: the popover may be made again to fit).
    static SNAPSHOT: RefCell<Option<Snapshot>> = const { RefCell::new(None) };
    /// The app whose list is open, with the number [`set_open`] gave that list: apps deltas for other apps are not its
    /// business, and a list that was replaced must not close the one that replaced it.
    static OPEN: RefCell<Option<(u64, AppId)>> = const { RefCell::new(None) };
    /// The number of the list opened last.
    static OPENED: Cell<u64> = const { Cell::new(0) };
    /// The app's windows after the latest change the list has not taken yet (`None` inside: the app is gone).
    static UPDATE: RefCell<Option<Option<AppInfo>>> = const { RefCell::new(None) };
}

/// Asks for the window list of `snapshot` above `anchor` (UI thread). The app window opens it on its next turn.
pub fn submit(snapshot: Snapshot, anchor: Anchor) {
    SNAPSHOT.with(|s| *s.borrow_mut() = Some(snapshot));
    crate::popover::submit(Request::Windows { anchor });
}

/// Asks for the hover preview of `snapshot` above `anchor` (UI thread): the same cards as the list, in a pinned popup that
/// never takes the foreground. It replaces the preview that is open.
pub fn submit_preview(snapshot: Snapshot, anchor: Anchor) {
    SNAPSHOT.with(|s| *s.borrow_mut() = Some(snapshot));
    crate::popover::submit(Request::Preview { anchor });
}

/// The snapshot to build the content from.
pub(super) fn current() -> Snapshot {
    SNAPSHOT.with(|s| s.borrow().clone()).unwrap_or_default()
}

/// The list of `app` is open (`None`: none is). Returns the list's number, which [`set_closed`] takes (never 0).
pub(super) fn set_open(app: Option<AppId>) -> u64 {
    let number = OPENED.get() + 1;
    OPENED.set(number);
    let none = app.is_none();
    OPEN.with(|o| *o.borrow_mut() = app.map(|a| (number, a)));
    UPDATE.with(|u| *u.borrow_mut() = None);
    if none {
        SNAPSHOT.with(|s| *s.borrow_mut() = None);
    }
    number
}

/// The list `number` closed. A list that another one replaced has nothing to forget: the popover made the new content
/// before it closed the old one, so `OPEN` and `SNAPSHOT` are the new list's.
pub(super) fn set_closed(number: u64) {
    if OPEN.with(|o| o.borrow().as_ref().is_some_and(|(n, _)| *n == number)) {
        OPEN.with(|o| *o.borrow_mut() = None);
        UPDATE.with(|u| *u.borrow_mut() = None);
        SNAPSHOT.with(|s| *s.borrow_mut() = None);
    }
}

/// The app's windows after the latest [`update`], once.
pub(super) fn take_update() -> Option<Option<AppInfo>> {
    UPDATE.with(|u| u.borrow_mut().take())
}

/// The dock's apps changed (call on every apps delta with `dock` set): an open list follows its app's windows: the cards
/// of the windows that closed go, a new window comes at the end, and the popover closes when none is left. Nothing
/// happens, and nothing is asked of the popup host, while no list is open.
pub fn update(model: &Model) {
    update_with(|id| model.app(id), popup::content_changed);
}

/// [`update`] with the model's answer and the wake-up of the popup host given. `true` when a list is open.
pub(super) fn update_with(
    app_of: impl FnOnce(&AppId) -> Option<AppInfo>,
    wake: impl FnOnce(),
) -> bool {
    let Some((_, app)) = OPEN.with(|o| o.borrow().clone()) else {
        return false;
    };
    UPDATE.with(|u| *u.borrow_mut() = Some(app_of(&app)));
    wake();
    true
}

#[cfg(test)]
mod tests;
