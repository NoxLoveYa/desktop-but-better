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

/// Right click on the monogram: the dbb menu (About, Appearance…, Settings…, Restart dbb, Quit dbb). Opens on the app's
/// next turn of the loop (`crate::menus`), which is also where the pick arrives; `owner` is that window.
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

/// The glass menu hangs below the item, its left edge on the item's (macOS menus).
fn below(anchor: &Anchor) -> popup::Anchor {
    popup::Anchor::Below(anchor.rect)
}

/// A popover hangs below the item, centred on it (the clock is in the middle of the bar).
fn centred(anchor: &Anchor) -> popup::Anchor {
    popup::Anchor::BelowCentred(anchor.rect)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menus_hang_below_the_item() {
        let rect = Rect {
            left: 10,
            top: 4,
            right: 60,
            bottom: 28,
        };
        let a = Anchor {
            rect,
            device: r"\\.\DISPLAY1".into(),
            dpi: 96,
        };
        assert_eq!(below(&a), popup::Anchor::Below(rect));
    }

    #[test]
    fn the_volume_popover_is_asked_for_under_the_speaker() {
        let rect = Rect {
            left: 1640,
            top: 4,
            right: 1672,
            bottom: 28,
        };
        open_volume(Anchor {
            rect,
            device: r"\\.\DISPLAY1".into(),
            dpi: 96,
        });
        assert_eq!(
            popover::take_pending(),
            Some(popover::Request::Volume {
                anchor: popup::Anchor::BelowCentred(rect)
            })
        );
    }

    #[test]
    fn the_network_popover_is_asked_for_under_the_network_glyph() {
        let rect = Rect {
            left: 1670,
            top: 4,
            right: 1702,
            bottom: 28,
        };
        open_network(Anchor {
            rect,
            device: r"\\.\DISPLAY1".into(),
            dpi: 96,
        });
        assert_eq!(
            popover::take_pending(),
            Some(popover::Request::Network {
                anchor: popup::Anchor::BelowCentred(rect)
            })
        );
    }

    #[test]
    fn the_battery_popover_is_asked_for_under_the_battery_item() {
        let rect = Rect {
            left: 1690,
            top: 4,
            right: 1750,
            bottom: 28,
        };
        open_battery(Anchor {
            rect,
            device: r"\\.\DISPLAY1".into(),
            dpi: 96,
        });
        assert_eq!(
            popover::take_pending(),
            Some(popover::Request::Battery {
                anchor: popup::Anchor::BelowCentred(rect)
            })
        );
    }

    #[test]
    fn the_tray_popover_is_asked_for_under_the_chevron() {
        let rect = Rect {
            left: 1600,
            top: 4,
            right: 1630,
            bottom: 28,
        };
        open_tray(Anchor {
            rect,
            device: r"\\.\DISPLAY1".into(),
            dpi: 96,
        });
        assert_eq!(
            popover::take_pending(),
            Some(popover::Request::Tray {
                anchor: popup::Anchor::BelowCentred(rect)
            })
        );
    }

    #[test]
    fn the_calendar_is_asked_for_under_the_clock() {
        let rect = Rect {
            left: 1700,
            top: 4,
            right: 1820,
            bottom: 28,
        };
        open_calendar(Anchor {
            rect,
            device: r"\\.\DISPLAY1".into(),
            dpi: 96,
        });
        assert_eq!(
            popover::take_pending(),
            Some(popover::Request::Calendar {
                anchor: popup::Anchor::BelowCentred(rect)
            })
        );
    }
}
