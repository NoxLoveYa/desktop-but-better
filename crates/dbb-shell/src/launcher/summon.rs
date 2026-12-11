//! What the panel tells the fullscreen rule (`fullscreen::summon`, docs/shell-design.md 4.4): that it opened, and how it
//! closed. The panel's window procedure must not touch the app's state, so this is a one-slot signal on the UI thread
//! that the app reads on its next turn; both ends wake the app with `WM_APP_FOREGROUND` (the message that already makes
//! it read the foreground and judge the monitors).

use std::cell::Cell;

use crate::popup::CloseReason;

thread_local! {
    /// How the panel closed since the app last asked: `Some(keep)`.
    static CLOSED: Cell<Option<bool>> = const { Cell::new(None) };
    /// A point on the monitor the panel moved to since the app last asked.
    static MOVED: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
}

/// The panel opened: the app judges the monitors again.
pub(super) fn opened() {
    CLOSED.set(None);
    MOVED.set(None);
    crate::msgs::post_foreground();
}

/// The panel put its window on another monitor, whose work area has `at` inside (its centre). The app reads it when it
/// needs to know where the panel is (`take_moved`); nothing is woken for it.
pub(super) fn moved(at: (i32, i32)) {
    MOVED.set(Some(at));
}

/// The monitor the panel moved to since the last call (once): a point on it.
pub(crate) fn take_moved() -> Option<(i32, i32)> {
    MOVED.take()
}

/// The panel closed. `keep`: see [`keeps_bars`].
pub(super) fn closed(keep: bool) {
    CLOSED.set(Some(keep));
    crate::msgs::post_foreground();
}

/// How the panel closed since the last call (once): `Some(keep)`.
pub(crate) fn take_closed() -> Option<bool> {
    CLOSED.take()
}

/// Do the bars of the monitor stay after this close? With a click on one of our own windows (`pressed_on_ours`: a mouse
/// button is down over a bar, the outside click that dismissed the panel) the user is using them, and with a pick that
/// hands the foreground to an app (`gives_foreground`) the app is about to show. That pick can come as a dismissal too
/// (the app took the focus during the close run), so it keeps the bars whatever the reason. Esc, a click on anything else
/// and a focus that went elsewhere end the summon: the user is back in the game.
pub(super) fn keeps_bars(
    reason: CloseReason,
    gives_foreground: bool,
    pressed_on_ours: bool,
) -> bool {
    gives_foreground
        || (matches!(reason, CloseReason::Dismissed | CloseReason::Away) && pressed_on_ours)
}

#[cfg(test)]
mod tests;
