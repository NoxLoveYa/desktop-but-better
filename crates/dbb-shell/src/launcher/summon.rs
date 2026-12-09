//! What the panel tells the fullscreen rule (`fullscreen::summon`, docs/shell-design.md 4.4): that it opened, and how it
//! closed. The panel's window procedure must not touch the app's state, so this is a one-slot signal on the UI thread
//! that the app reads on its next turn; both ends wake the app with `WM_APP_FOREGROUND` (the message that already makes
//! it read the foreground and judge the monitors).

use std::cell::Cell;

use crate::popup::CloseReason;

thread_local! {
    /// How the panel closed since the app last asked: `Some(keep)`.
    static CLOSED: Cell<Option<bool>> = const { Cell::new(None) };
}

/// The panel opened: the app judges the monitors again.
pub(super) fn opened() {
    CLOSED.set(None);
    crate::msgs::post_foreground();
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
/// hands the foreground to an app (`gives_foreground`) the app is about to show. Esc, a click on anything else and a
/// focus that went elsewhere end the summon: the user is back in the game.
pub(super) fn keeps_bars(
    reason: CloseReason,
    gives_foreground: bool,
    pressed_on_ours: bool,
) -> bool {
    match reason {
        CloseReason::Dismissed => pressed_on_ours,
        CloseReason::Content => gives_foreground,
    }
}

#[cfg(test)]
mod tests;
