//! The dock's menus (docs/visual-design.md 3, W14): right click on an icon, right click on the empty dock.
//!
//! The dock only raises the **request**; `crate::menus` builds the menu (the app actions of `actions::` for an icon, the
//! dock settings for the empty dock) on the app's next turn of the loop and opens it with `menu::open`.

use std::cell::RefCell;

use dbb_win::backdrop::Rect;
use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{KillTimer, SetTimer},
};

use super::start_gate::{self, Act, Gate};
use crate::apps::launch::Target;
use crate::apps::AppInfo;
use crate::menus::{self, Pending};
use crate::msgs;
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
    Item {
        app: Option<AppInfo>,
        pinned: bool,
        name: String,
        target: Option<Target>,
        anchor: Anchor,
    },
    /// The empty part of the dock.
    Empty { anchor: Anchor },
}

/// Where the glass menu goes: above the icon, centred on its top edge; at the cursor on the empty dock.
fn popup_anchor(request: &Request) -> popup::Anchor {
    match request {
        Request::Item { anchor, .. } => popup::Anchor::Above(Rect {
            left: anchor.x,
            top: anchor.y,
            right: anchor.x + 1,
            bottom: anchor.y + 1,
        }),
        Request::Empty { anchor } => popup::Anchor::Point {
            x: anchor.x,
            y: anchor.y,
        },
    }
}

thread_local! {
    /// The request that waits for the Start menu to leave the foreground (`start_gate`). UI thread only.
    static GATE: RefCell<Gate<Pending>> = RefCell::new(Gate::default());
}

/// Raises `request`: the menu opens on the app's next turn of the loop (`crate::menus`). When Start is the foreground
/// window it would hide the menu (it is drawn above every topmost window), so Start is closed first and the menu opens
/// when it has left the foreground (`on_foreground`), or after `start_gate::WAIT_MS` at the latest (`on_timer`).
/// `monitor`: the dock's monitor, whose taskbar window gets the close post.
pub fn request(request: Request, monitor: Rect) {
    let anchor = popup_anchor(&request);
    log::debug!("dock menu requested: {request:?}");
    let pending = match request {
        Request::Item {
            app, name, target, ..
        } => Pending::DockIcon {
            anchor,
            app,
            name,
            target,
        },
        Request::Empty { .. } => Pending::DockEmpty { anchor },
    };
    let start_front = crate::top_bar::start_is_front();
    match GATE.with(|g| g.borrow_mut().request(pending, start_front)) {
        Act::Open(p) => {
            kill_timer();
            menus::submit(p);
        }
        Act::CloseAndWait => {
            log::debug!("dock menu: Start is open: closing it first");
            if crate::top_bar::close_start(Some(monitor)) {
                set_timer(start_gate::WAIT_MS);
            } else {
                // No taskbar window to post to: the menu opens now, behind Start as it did before.
                log::debug!("dock menu: Start could not be closed: opening the menu anyway");
                on_timer();
            }
        }
        Act::Wait => {}
    }
}

/// The foreground changed (`WM_APP_FOREGROUND`): a menu that waited for Start opens once Start left the foreground.
pub fn on_foreground(start_front: bool) {
    if let Some(p) = GATE.with(|g| g.borrow_mut().foreground(start_front)) {
        kill_timer();
        menus::submit(p);
    }
}

/// The wait for Start ran out (`msgs::TIMER_MENU_START`): the waiting menu opens anyway.
pub fn on_timer() {
    kill_timer();
    if let Some(p) = GATE.with(|g| g.borrow_mut().timeout()) {
        log::debug!(
            "dock menu: Start did not leave the foreground in time: opening the menu anyway"
        );
        menus::submit(p);
    }
}

fn set_timer(ms: u32) {
    let app = msgs::app_hwnd();
    if app != 0 {
        // SAFETY: our own window and timer id; setting it again restarts it.
        unsafe { SetTimer(Some(HWND(app as *mut _)), msgs::TIMER_MENU_START, ms, None) };
    }
}

fn kill_timer() {
    let app = msgs::app_hwnd();
    if app != 0 {
        // SAFETY: our own window and timer id; killing a timer that is not set is an error value.
        let _ = unsafe { KillTimer(Some(HWND(app as *mut _)), msgs::TIMER_MENU_START) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icon_menu_opens_above_the_icon_top_and_the_empty_dock_menu_at_the_cursor() {
        let at = Anchor { x: 400, y: 1300 };
        let item = Request::Item {
            app: None,
            pinned: true,
            name: "Notes".into(),
            target: None,
            anchor: at,
        };
        assert_eq!(
            popup_anchor(&item),
            popup::Anchor::Above(Rect {
                left: 400,
                top: 1300,
                right: 401,
                bottom: 1301
            })
        );
        assert_eq!(
            popup_anchor(&Request::Empty { anchor: at }),
            popup::Anchor::Point { x: 400, y: 1300 }
        );
    }
}
