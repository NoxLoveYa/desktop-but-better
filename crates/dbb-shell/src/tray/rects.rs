//! Where the tray icons are on screen, for `Shell_NotifyIconGetRect` (`dwData` 3, `dbb_win::tray::rect`).
//!
//! An app that opens a menu or a window next to its icon asks the taskbar for the icon's rectangle. The host's thread answers
//! it, so the UI publishes the places it drew the icons at: for each bar, the slot of every icon the bar shows in its row
//! and the chevron. An icon is looked up on the monitor of the last click first (the bar the user is working with), else on
//! any bar that draws it; an icon no bar draws (it is in the popover) answers with the chevron's rectangle, the place the
//! popover hangs from; an icon that is not in the list at all is unknown (explorer is asked, as before).

pub mod strip;

use std::collections::BTreeMap;
use std::sync::{LazyLock, Mutex, MutexGuard};

use dbb_win::tray::rect::{self, Request};
use dbb_win::tray::table::IconKey;

use crate::bar::Rect;

/// One icon of a bar's list and where that bar draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub key: IconKey,
    pub hwnd: isize,
    pub uid: u32,
    /// The icon's plate on screen; `None`: this bar does not draw it (the popover has it).
    pub rect: Option<Rect>,
}

impl Slot {
    /// Whether this is the icon a request names: by GUID when the call carries one, else by `(hWnd, uID)`.
    fn is(&self, who: &Request) -> bool {
        let by_guid = who.guid != [0; 16] && self.key == IconKey::Guid(who.guid);
        by_guid || (who.hwnd != 0 && self.hwnd as u32 == who.hwnd && self.uid == who.uid)
    }
}

#[derive(Default)]
struct BarRects {
    icons: Vec<Slot>,
    /// The chevron's plate (the tray popover hangs from it).
    chevron: Option<Rect>,
    /// The bar itself and its monitor, for `ABM_GETTASKBARPOS`.
    place: Option<Place>,
}

/// Where a bar is on screen: its strip (the part a menu hangs below) and the monitor it is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub strip: Rect,
    pub monitor: Rect,
}

/// What every bar published, and the bar the last click was on.
#[derive(Default)]
pub struct Rects {
    bars: BTreeMap<String, BarRects>,
    preferred: Option<String>,
}

impl Rects {
    /// Bar `device` draws `icons` (every icon of the list, with its slot or none) and the chevron `chevron`.
    pub fn publish(&mut self, device: &str, icons: Vec<Slot>, chevron: Option<Rect>) {
        let bar = self.bars.entry(device.to_string()).or_default();
        bar.icons = icons;
        bar.chevron = chevron;
    }

    /// Bar `device` is at `place` (its strip and its monitor).
    pub fn publish_place(&mut self, device: &str, place: Place) {
        self.bars.entry(device.to_string()).or_default().place = Some(place);
    }

    /// The bar `ABM_GETTASKBARPOS` describes: the one of the last click, else the one on the primary monitor (the monitor
    /// whose corner is the origin of the screen), else any. `None`: no bar published a place.
    pub fn taskbar_place(&self) -> Option<Place> {
        let places = || self.ordered().filter_map(|b| b.place);
        let preferred = self
            .preferred
            .as_ref()
            .and_then(|d| self.bars.get(d))
            .and_then(|b| b.place);
        preferred
            .or_else(|| places().find(|p| (p.monitor.left, p.monitor.top) == (0, 0)))
            .or_else(|| places().next())
    }

    /// Bar `device` is gone.
    pub fn forget(&mut self, device: &str) {
        self.bars.remove(device);
        if self.preferred.as_deref() == Some(device) {
            self.preferred = None;
        }
    }

    /// The user clicked on bar `device`: its slots answer first from now on.
    pub fn prefer(&mut self, device: &str) {
        if self.preferred.as_deref() != Some(device) {
            self.preferred = Some(device.to_string());
        }
    }

    /// The bars, the preferred one first.
    fn ordered(&self) -> impl Iterator<Item = &BarRects> {
        let first = self.preferred.as_ref().and_then(|d| self.bars.get(d));
        first.into_iter().chain(
            self.bars
                .iter()
                .filter(|(d, _)| self.preferred.as_ref() != Some(*d))
                .map(|(_, b)| b),
        )
    }

    /// The rectangle to answer for the icon `who`; `None` when no bar's list holds it.
    pub fn find(&self, who: &Request) -> Option<Rect> {
        let mut known = false;
        for bar in self.ordered() {
            if let Some(slot) = bar.icons.iter().find(|s| s.is(who)) {
                known = true;
                if slot.rect.is_some() {
                    return slot.rect;
                }
            }
        }
        // Drawn by no bar: it is in the popover, under the chevron.
        known
            .then(|| self.ordered().find_map(|b| b.chevron))
            .flatten()
    }
}

static RECTS: LazyLock<Mutex<Rects>> = LazyLock::new(|| Mutex::new(Rects::default()));

fn lock() -> MutexGuard<'static, Rects> {
    RECTS.lock().unwrap_or_else(|p| p.into_inner())
}

/// [`Rects::publish`] on the shared registry (the UI thread, when it lays a bar out).
pub fn publish(device: &str, icons: Vec<Slot>, chevron: Option<Rect>) {
    lock().publish(device, icons, chevron);
}

/// [`Rects::publish_place`] on the shared registry (the UI thread, when it lays a bar out).
pub fn publish_place(device: &str, place: Place) {
    lock().publish_place(device, place);
}

/// [`Rects::taskbar_place`] on the shared registry (the host's thread, for `ABM_GETTASKBARPOS`).
pub fn taskbar_place() -> Option<Place> {
    lock().taskbar_place()
}

/// [`Rects::forget`] on the shared registry.
pub fn forget(device: &str) {
    lock().forget(device);
}

/// [`Rects::prefer`] on the shared registry.
pub fn prefer(device: &str) {
    lock().prefer(device);
}

/// [`answer_request`] on the bytes of a call (the tests send what shell32 sends).
#[cfg(test)]
pub fn answer(bytes: &[u8]) -> Option<isize> {
    answer_request(&rect::parse_request(bytes)?)
}

/// The reply to a `dwData` 3 call: `Some(LRESULT)` when the icon is one we hold a place for, `None` when it is not in our
/// list (the call goes on to explorer).
pub fn answer_request(request: &Request) -> Option<isize> {
    let r = lock().find(request)?;
    Some(rect::reply(request.op, (r.left, r.top, r.right, r.bottom)))
}

#[cfg(test)]
mod tests;
