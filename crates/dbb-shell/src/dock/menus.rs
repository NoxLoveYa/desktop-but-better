//! The dock's menus (docs/visual-design.md 3, W14): right click on an icon, right click on the empty dock.
//!
//! The dock only raises the **request**; `crate::menus` builds the menu (the app actions of `actions::` for an icon, the
//! dock settings for the empty dock) on the app's next turn of the loop and opens it with `menu::open`.

use dbb_win::backdrop::Rect;

use crate::apps::launch::Target;
use crate::apps::AppInfo;
use crate::menus::{self, Pending};
use crate::popup;

/// Where the menu opens: screen pixels, the top centre of the icon (or the cursor on the empty dock).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Anchor {
    pub x: i32,
    pub y: i32,
}

/// A menu the dock wants opened.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// An icon: the app it stands for (windows, foreground, ...) when it is running, whether it is pinned, its label,
    /// and what it points at (the pin, or the app's image) for an app that is not running.
    Item { app: Option<AppInfo>, pinned: bool, name: String, target: Option<Target>, anchor: Anchor },
    /// The empty part of the dock.
    Empty { anchor: Anchor },
}

/// Where the glass menu goes: above the icon, centred on its top edge; at the cursor on the empty dock.
fn popup_anchor(request: &Request) -> popup::Anchor {
    match request {
        Request::Item { anchor, .. } => {
            popup::Anchor::Above(Rect { left: anchor.x, top: anchor.y, right: anchor.x + 1, bottom: anchor.y + 1 })
        }
        Request::Empty { anchor } => popup::Anchor::Point { x: anchor.x, y: anchor.y },
    }
}

/// Raises `request`: the menu opens on the app's next turn of the loop (`crate::menus`).
pub fn request(request: Request) {
    let anchor = popup_anchor(&request);
    log::debug!("dock menu requested: {request:?}");
    menus::submit(match request {
        Request::Item { app, name, target, .. } => Pending::DockIcon { anchor, app, name, target },
        Request::Empty { .. } => Pending::DockEmpty { anchor },
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icon_menu_opens_above_the_icon_top_and_the_empty_dock_menu_at_the_cursor() {
        let at = Anchor { x: 400, y: 1300 };
        let item = Request::Item { app: None, pinned: true, name: "Notes".into(), target: None, anchor: at };
        assert_eq!(
            popup_anchor(&item),
            popup::Anchor::Above(Rect { left: 400, top: 1300, right: 401, bottom: 1301 })
        );
        assert_eq!(popup_anchor(&Request::Empty { anchor: at }), popup::Anchor::Point { x: 400, y: 1300 });
    }
}
