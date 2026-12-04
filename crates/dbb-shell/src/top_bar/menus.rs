//! The menu requests of the top bar. W7b only asks; W11 (`menu::open`, `popup::Host`) shows a menu and W14 fills these
//! functions with the models of `visual-design.md` §3 (dbb menu, app menu) and their actions.
//!
//! The signatures are the contract: a request carries where the item is on the screen (the menu opens below it) and what
//! it is about, and returns at once. The picked row comes back to `owner` as `WM_APP_MENU` (W11).

use crate::apps::{AppId, Hwnd};
use crate::bar::Rect;

/// The item a menu opens under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Anchor {
    /// The item's plate in virtual-desktop pixels.
    pub rect: Rect,
    /// The monitor (`\\.\DISPLAY1`) of the bar, whose scale the menu takes.
    pub device: String,
    /// Scale of that monitor (96 = 100 %).
    pub dpi: u32,
}

/// The app the app menu is about: the front app of the bar's monitor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppTarget {
    pub app: AppId,
    /// Its most recently active window on this monitor (the one "Close window" and "Minimise" act on).
    pub window: Hwnd,
    /// The name the bar shows (the menu's header).
    pub name: String,
}

/// Right click on the monogram: the dbb menu (About, Appearance…, Settings…, Restart dbb, Quit dbb).
pub fn open_dbb_menu(anchor: Anchor, owner: isize) {
    log::debug!("dbb menu requested under {:?} on {} (owner {owner:#x}); W14 fills it", anchor.rect, anchor.device);
}

/// Click on the app name: the app menu (header, New window, Minimise, Hide others, Close window, Quit app).
pub fn open_app_menu(anchor: Anchor, target: AppTarget, owner: isize) {
    log::debug!(
        "app menu for {} ({:?}, window {:#x}) requested under {:?} on {} (owner {owner:#x}); W14 fills it",
        target.name,
        target.app,
        target.window,
        anchor.rect,
        anchor.device
    );
}
