//! The places a bar drew its tray icons at, published for `Shell_NotifyIconGetRect` (`crate::tray::rects`).

use super::Geometry;
use crate::bar::Rect;
use crate::top_bar::compose::{Frame, Item};
use crate::tray::rects::{self, Place, Slot};
use crate::tray::IconView;

/// The slots of bar `device`'s list on screen and its chevron: the plates of the click areas (as high as the bar, so a menu
/// that hangs from the rectangle opens under the bar), moved by the bar window's place.
pub(super) fn publish(device: &str, g: &Geometry, frame: &Frame, icons: &[IconView]) {
    let (slots, chevron) = screen_slots((g.window.left, g.window.top), icons, |i| frame.area(i));
    rects::publish(device, slots, chevron);
    rects::publish_place(device, place_of(g));
}

/// The bar's strip on screen (its window's width, `strip_h` high) and its monitor: what `ABM_GETTASKBARPOS` reports.
fn place_of(g: &Geometry) -> Place {
    Place {
        strip: Rect {
            left: g.window.left,
            top: g.window.top,
            right: g.window.right,
            bottom: g.window.top + g.strip_h,
        },
        monitor: g.monitor,
    }
}

/// Pure part of [`publish`]: `area` gives the plate of an item in window pixels, `origin` is the window's corner on screen.
fn screen_slots(
    origin: (i32, i32),
    icons: &[IconView],
    area: impl Fn(Item) -> Option<Rect>,
) -> (Vec<Slot>, Option<Rect>) {
    let on_screen = |r: Rect| Rect {
        left: origin.0 + r.left,
        top: origin.1 + r.top,
        right: origin.0 + r.right,
        bottom: origin.1 + r.bottom,
    };
    let slots = icons
        .iter()
        .enumerate()
        .map(|(n, v)| Slot {
            key: v.key.clone(),
            hwnd: v.hwnd,
            uid: v.uid,
            rect: u16::try_from(n)
                .ok()
                .and_then(|n| area(Item::TrayIcon(n)))
                .map(on_screen),
        })
        .collect();
    (slots, area(Item::Tray).map(on_screen))
}

#[cfg(test)]
mod tests;
