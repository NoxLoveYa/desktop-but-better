//! The menu requests of the top bar. The bar only asks; `crate::menus` (W14) builds the models of `visual-design.md` §3
//! (dbb menu, app menu) and runs their actions, `menu::open` (W11) shows them.
//!
//! The signatures are the contract: a request carries where the item is on the screen (the menu opens below it) and what
//! it is about, and returns at once. The picked row comes back to the app window as `WM_APP_MENU` (W11).

use crate::apps::{AppId, Hwnd};
use crate::bar::Rect;
use crate::menus::{self, Pending};
use crate::popover;
use crate::popup;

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

/// Right click on the monogram: the dbb menu (About, Windows Settings, Task Manager, Appearance…, Settings…, Show
/// Windows taskbar, Restart dbb, Quit dbb). Opens on the app's next turn of the loop (`crate::menus`), which is also where the pick arrives; `owner` is that window.
pub fn open_dbb_menu(anchor: Anchor, owner: isize) {
    log::debug!(
        "dbb menu requested under {:?} on {} (owner {owner:#x})",
        anchor.rect,
        anchor.device
    );
    menus::submit(Pending::Dbb {
        anchor: below(&anchor),
    });
}

/// Click on the app name: the app menu (header, New window, Minimise, Hide others, Close window, Quit app).
pub fn open_app_menu(anchor: Anchor, target: AppTarget, owner: isize) {
    log::debug!(
        "app menu for {} ({:?}, window {:#x}) requested under {:?} on {} (owner {owner:#x})",
        target.name,
        target.app,
        target.window,
        anchor.rect,
        anchor.device
    );
    menus::submit(Pending::App {
        anchor: below(&anchor),
        target,
    });
}

/// Click on the clock: the calendar popover, centred under the clock. Opens on the app's next turn of the loop
/// (`crate::popover`).
pub fn open_calendar(anchor: Anchor) {
    log::debug!(
        "calendar requested under {:?} on {}",
        anchor.rect,
        anchor.device
    );
    popover::submit(popover::Request::Calendar {
        anchor: centred(&anchor),
    });
}

/// Click on the volume item: the volume popover, centred under the speaker. Opens on the app's next turn of the loop.
pub fn open_volume(anchor: Anchor) {
    log::debug!(
        "volume popover requested under {:?} on {}",
        anchor.rect,
        anchor.device
    );
    popover::submit(popover::Request::Volume {
        anchor: centred(&anchor),
    });
}

/// Click on the display item: the display popover, centred under the sun. Opens on the app's next turn of the loop.
pub fn open_display(anchor: Anchor) {
    log::debug!(
        "display popover requested under {:?} on {}",
        anchor.rect,
        anchor.device
    );
    popover::submit(popover::Request::Display {
        anchor: centred(&anchor),
    });
}

/// Right click on the microphone item: the microphone popover, centred under the glyph. Opens on the app's next turn of the
/// loop.
pub fn open_microphone(anchor: Anchor) {
    log::debug!(
        "microphone popover requested under {:?} on {}",
        anchor.rect,
        anchor.device
    );
    popover::submit(popover::Request::Microphone {
        anchor: centred(&anchor),
    });
}

/// Click on the network item: the network popover, centred under the glyph. Opens on the app's next turn of the loop.
pub fn open_network(anchor: Anchor) {
    log::debug!(
        "network popover requested under {:?} on {}",
        anchor.rect,
        anchor.device
    );
    popover::submit(popover::Request::Network {
        anchor: centred(&anchor),
    });
}

/// Click on the Bluetooth item: the Bluetooth popover, centred under the rune. Opens on the app's next turn of the loop.
pub fn open_bluetooth(anchor: Anchor) {
    log::debug!(
        "bluetooth popover requested under {:?} on {}",
        anchor.rect,
        anchor.device
    );
    popover::submit(popover::Request::Bluetooth {
        anchor: centred(&anchor),
    });
}

/// Click on the keyboard item: the keyboard popover, centred under the language. Opens on the app's next turn of the loop.
pub fn open_keyboard(anchor: Anchor) {
    log::debug!(
        "keyboard popover requested under {:?} on {}",
        anchor.rect,
        anchor.device
    );
    popover::submit(popover::Request::Keyboard {
        anchor: centred(&anchor),
    });
}

/// Click on the stats item: the stats popover, centred under the item. Opens on the app's next turn of the loop.
pub fn open_stats(anchor: Anchor) {
    log::debug!(
        "stats popover requested under {:?} on {}",
        anchor.rect,
        anchor.device
    );
    popover::submit(popover::Request::Stats {
        anchor: centred(&anchor),
    });
}

/// Click on the battery item: the battery popover, centred under the item. Opens on the app's next turn of the loop.
pub fn open_battery(anchor: Anchor) {
    log::debug!(
        "battery popover requested under {:?} on {}",
        anchor.rect,
        anchor.device
    );
    popover::submit(popover::Request::Battery {
        anchor: centred(&anchor),
    });
}

/// Click on the tray chevron: the tray popover, centred under the chevron. Opens on the app's next turn of the loop.
pub fn open_tray(anchor: Anchor) {
    log::debug!(
        "tray popover requested under {:?} on {}",
        anchor.rect,
        anchor.device
    );
    popover::submit(popover::Request::Tray {
        anchor: centred(&anchor),
    });
}

/// Click on the media item's cover or text: the media popover, centred under the whole item (cover, text and buttons). Opens
/// on the app's next turn of the loop.
pub fn open_media(anchor: Anchor) {
    log::debug!(
        "media popover requested under {:?} on {}",
        anchor.rect,
        anchor.device
    );
    popover::submit(popover::Request::Media {
        anchor: centred(&anchor),
    });
}

/// The glass menu hangs below the item, its left edge on the item's (macOS menus).
fn below(anchor: &Anchor) -> popup::Anchor {
    popup::Anchor::Below(anchor.rect)
}

/// A popover hangs below the item, centred on it (the clock is in the middle of the bar).
fn centred(anchor: &Anchor) -> popup::Anchor {
    popup::Anchor::BelowCentred(anchor.rect)
}

#[cfg(test)]
mod tests;
