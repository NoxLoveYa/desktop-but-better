//! Glass menus (docs/visual-design.md 3, docs/shell-design.md 9 "Contracts", W11): the menu model, its layout, the
//! keyboard and pointer state machine, and the painting, on the popup host (`crate::popup`).
//!
//! ```text
//! model.rs    MenuModel, Row           what a menu says (built by W14)
//! nav.rs      Nav                      selection, submenus, keys, access keys, hover delay (pure)
//! layout.rs   layout()                 boxes of one level (pure, text widths injected)
//! style.rs    sizes, palette           the look, light and dark glass, high contrast
//! paint.rs    Painter                  a level into a GlassWindow
//! session.rs  Menu                     popup::Content: levels, places, events, the pick
//! ```
//!
//! # Using it
//!
//! ```ignore
//! let model = MenuModel::new(vec![
//!     Row::header("Finder"),
//!     Row::item(ID_NEW, "New window").with_glyph(Glyph::Plus).with_shortcut("Ctrl+N"),
//!     Row::Separator,
//!     Row::item(ID_QUIT, "Quit app").with_glyph(Glyph::Quit),
//! ]);
//! // `ctx`: the app's CompHost and the glass look; `Anchor::Above(item_rect)` for the dock, `Anchor::Below` for the top bar.
//! menu::open(&Context { host: &self.host, look }, model, Anchor::Below(item), self.hwnd, None)?;
//! // Later, in the app window's procedure: WM_APP_MENU, wParam = the picked id. Nothing is sent when the menu is
//! // dismissed (Escape, an outside click, focus loss).
//! ```

#![allow(dead_code)] // first callers: the menu wiring (W14)

mod layout;
mod model;
mod nav;
mod paint;
mod session;
/// The sizes and colours of the menus, shared with the popovers (`crate::popover`): one look.
pub(crate) mod style;

use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::WM_APP};

#[allow(unused_imports)] // `Row` is for the menu builders (W14)
pub use model::{MenuModel, Row};

use crate::popup::{self, screen};
#[allow(unused_imports)]
// for the callers: `menu::open(&menu::Context {..}, .., menu::Anchor::Below(..), ..)`
pub use crate::popup::{Anchor, Context};

/// Posted to the owner window when an item was picked: `wParam` = the item's `id`, `lParam` = 0. The picking menu is
/// closed and the foreground is back with the user's window when this arrives.
// The number (0x28) is clear of the `msgs::WM_APP_*` values (1 to 0x16); `msgs::APP_MESSAGES` lists every id and a test
// fails when two are equal or the `msgs` block reaches this one.
pub const WM_APP_MENU: u32 = WM_APP + 40;

/// Opens `model` next to `anchor` (screen pixels) on the monitor the anchor is on; closes any popup that is open.
/// The menu takes the foreground and the mouse until it closes, then gives the foreground back. Access keys are
/// filled in for items that have none. `hands_over`: the id of a row whose pick opens another popup at once (the
/// foreground then goes straight from this menu to that popup, not back to the user's window in between).
pub fn open(
    ctx: &Context<'_>,
    model: MenuModel,
    anchor: Anchor,
    owner: HWND,
    hands_over: Option<u32>,
) -> Result<(), String> {
    let (px, py) = screen::anchor_point(anchor);
    let (work, dpi) = screen::work_area_at(px, py).ok_or("menu: no monitor at the anchor")?;
    let menu = session::Menu::new(
        model.with_access_keys(),
        anchor,
        work,
        dpi,
        owner.0 as isize,
    )
    .with_hands_over(hands_over);
    popup::open(ctx, Box::new(menu))
}

/// Closes the open menu without a pick (a bar was clicked, the display changed).
pub fn dismiss() {
    popup::dismiss();
}

/// A menu (or another popup) is open.
pub fn is_open() -> bool {
    popup::is_open()
}
