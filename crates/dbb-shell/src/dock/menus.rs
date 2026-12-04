//! The dock's menus (docs/visual-design.md 3, W14): right click on an icon, right click on the empty dock.
//!
//! W7a only raises the **request**; W14 turns it into a `menu::open(model, Anchor, owner)`: the app actions of
//! `actions::` for an icon (window list, New window, Pin/Unpin, Show in Explorer, Close all windows, Quit) and the dock
//! settings for the empty dock (Magnification, Appearance, Light/dark, Dock settings...).

use crate::apps::AppInfo;

/// Where the menu opens: screen pixels, the top centre of the icon (or the cursor on the empty dock).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Anchor {
    pub x: i32,
    pub y: i32,
}

/// A menu the dock wants opened.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// An icon: the app it stands for (windows, foreground, ...) when it is running, whether it is pinned, its label.
    Item { app: Option<AppInfo>, pinned: bool, name: String, anchor: Anchor },
    /// The empty part of the dock.
    Empty { anchor: Anchor },
}

/// Raises `request`. W14 replaces the body with the menu; until then the request is only logged.
pub fn request(request: Request) {
    match &request {
        Request::Item { name, pinned, app, anchor } => log::debug!(
            "dock menu requested: icon {name:?} (pinned {pinned}, {} window(s)) at {},{}",
            app.as_ref().map_or(0, |a| a.windows.len()),
            anchor.x,
            anchor.y
        ),
        Request::Empty { anchor } => log::debug!("dock menu requested: empty dock at {},{}", anchor.x, anchor.y),
    }
}
