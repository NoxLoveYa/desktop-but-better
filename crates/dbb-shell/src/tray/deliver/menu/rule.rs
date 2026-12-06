//! The decisions of the menu watch, pure: is this window an app's tray menu on the wrong monitor, and where does it go.

use windows::Win32::UI::WindowsAndMessaging::{
    WS_CAPTION, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

/// `(left, top, right, bottom)` in physical screen pixels.
pub(super) type Rect = (i32, i32, i32, i32);

/// Moves made for one click, at most: an app that puts its menu back every time is left alone after that.
pub(super) const MAX_MOVES: u32 = 3;

/// The monitor of the icon that was clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Screen {
    /// `HMONITOR` as a number: a window is "on" this monitor when `MonitorFromWindow` gives it.
    pub id: isize,
    pub monitor: Rect,
    pub work: Rect,
}

/// The window class of a Win32 menu.
const MENU_CLASS: &str = "#32768";

/// Does a window look like a menu: the class `#32768` (a classic menu), or a window without a caption that is a popup or
/// a topmost tool window (the custom menus of apps). Logitech G HUB's menu is the second kind: a
/// `WinUIDesktopWin32WindowClass` window with style 0x04030000 (no `WS_POPUP`, no caption) and ex style 0x88
/// (`WS_EX_TOPMOST | WS_EX_TOOLWINDOW`), read live on 2026-12-06. A window with a caption is the app's own window and never
/// moves, whatever its size. `style`: `GWL_STYLE`; `ex_style`: `GWL_EXSTYLE`.
pub(super) fn looks_like_menu(class: &str, style: u32, ex_style: u32) -> bool {
    let captioned = style & WS_CAPTION.0 == WS_CAPTION.0;
    let topmost_tool =
        ex_style & (WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0) == WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0;
    class == MENU_CLASS || (!captioned && (style & WS_POPUP.0 != 0 || topmost_tool))
}

/// One window that was shown or moved, as the watch reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Seen {
    /// [`looks_like_menu`].
    pub menu_like: bool,
    pub rect: Rect,
    /// `HMONITOR` of `MonitorFromWindow`.
    pub monitor: isize,
    /// Its rectangle when the click was made, if it was visible then (the app's own window, not a new menu).
    pub before: Option<Rect>,
    /// Its size when we last moved it: a window that changes size after the move (another DPI) is centred again.
    pub moved_size: Option<(i32, i32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    Leave,
    /// `SetWindowPos` to this top-left corner.
    Move(i32, i32),
}

fn size(r: Rect) -> (i32, i32) {
    (r.2 - r.0, r.3 - r.1)
}

/// A menu is smaller than half the monitor in both directions; the app's window is not.
fn menu_sized(rect: Rect, monitor: Rect) -> bool {
    let ((w, h), (mw, mh)) = (size(rect), size(monitor));
    w > 0 && h > 0 && w < mw / 2 && h < mh / 2
}

/// Where a menu of `(w, h)` goes for an icon at `anchor`: centred on `anchor.0`, its top at `anchor.1` (the bottom edge of
/// the bar), kept inside `work`. Where it is too big for the area the left and top edges win.
pub(super) fn place(anchor: (i32, i32), (w, h): (i32, i32), work: Rect) -> (i32, i32) {
    let x = (anchor.0 - w / 2).min(work.2 - w).max(work.0);
    let y = anchor.1.min(work.3 - h).max(work.1);
    (x, y)
}

/// What to do with a window of the app's process after a click at `anchor` (on `screen`), with `moves` made already.
pub(super) fn decide(seen: &Seen, anchor: (i32, i32), screen: &Screen, moves: u32) -> Verdict {
    if moves >= MAX_MOVES || !seen.menu_like || !menu_sized(seen.rect, screen.monitor) {
        return Verdict::Leave;
    }
    // Visible at the click and not where it was: the app's own window being moved or resized, not a menu.
    if seen.before.is_some_and(|b| b != seen.rect) {
        return Verdict::Leave;
    }
    let to = place(anchor, size(seen.rect), screen.work);
    let off_screen = seen.monitor != screen.id;
    // Moved by us onto the right monitor, then resized (the other monitor has another DPI): centred again with the new size.
    let resized = seen.moved_size.is_some_and(|s| s != size(seen.rect));
    if (off_screen || resized) && to != (seen.rect.0, seen.rect.1) {
        Verdict::Move(to.0, to.1)
    } else {
        Verdict::Leave
    }
}

#[cfg(test)]
mod tests;
