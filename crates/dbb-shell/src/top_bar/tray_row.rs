//! The tray icons in the top bar itself (docs/shell-design.md 6.5, docs/visual-design.md 4). Pure.
//!
//! ```text
//! collapsed   ...clock...                 [‹] [speaker] [network] [battery] [bell]
//! expanded    ...clock...   [a] [b] [c] [›] [speaker] [network] [battery] [bell]
//! too narrow  ...clock...   [a] [b] [v] [›] [speaker] ...        ([v]: the rest, in the tray popover)
//! ```
//!
//! The chevron next to the speaker toggles the row and never moves: collapsed it shows only the chevron, pointing left (the
//! icons are to be shown); expanded the icons grow to its left and it points right (they are to be hidden), so the pointer
//! stays on it. The state is `top_bar.tray_expanded`, per monitor.
//! [`fit`] says how many icons the room holds; the compose module places them. [`Gestures`] is what a pointer on an icon
//! means for the app (the events of `dbb_win::tray::table`, the same as in the popover), with the clock injected.

use dbb_win::tray::table::{
    click_events, wants_popup_events, Button, IconKey, NIN_POPUPCLOSE, NIN_POPUPOPEN, WM_MOUSEMOVE,
};

use crate::bar::Rect;
use crate::tray::IconView;

/// At most this many icons are drawn in the bar (the quad and image slots of the window are made for them); the popover
/// shows the rest.
pub const MAX_INLINE: usize = 24;

/// What the row shows: whether the icons are shown, and how many there are to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrayRow {
    pub expanded: bool,
    /// How many tray icons there are (visible ones, in the order apps added them).
    pub icons: usize,
}

/// How much of the row fits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fit {
    /// How many icons are drawn, the first ones.
    pub shown: usize,
    /// The "more" item follows them: the popover has the rest.
    pub more: bool,
}

impl Fit {
    /// The width of the row with these widths: the chevron, the icons, the "more" item (the compose module takes the three
    /// parts one by one, from the chevron outwards).
    #[cfg(test)]
    pub fn width(&self, chevron_w: i32, icon_w: i32, more_w: i32) -> i32 {
        chevron_w + self.shown as i32 * icon_w + if self.more { more_w } else { 0 }
    }
}

/// What `room` pixels hold of the row of `n` icons: `None` when not even the chevron fits. Collapsed: the chevron alone.
/// Expanded: every icon when they all fit; else the icons that fit before a "more" item (which needs `more_w`); when no
/// room is left for it the chevron stays alone (the icons are in the popover).
pub fn fit(
    room: i32,
    chevron_w: i32,
    icon_w: i32,
    more_w: i32,
    n: usize,
    expanded: bool,
) -> Option<Fit> {
    if room < chevron_w {
        return None;
    }
    let none = Fit {
        shown: 0,
        more: false,
    };
    if !expanded || n == 0 {
        return Some(none);
    }
    let left = room - chevron_w;
    if n <= MAX_INLINE && n as i32 * icon_w <= left {
        return Some(Fit {
            shown: n,
            more: false,
        });
    }
    if left < more_w {
        return Some(none);
    }
    let shown = (((left - more_w) / icon_w.max(1)).max(0) as usize)
        .min(MAX_INLINE)
        .min(n);
    Some(Fit { shown, more: true })
}

/// The point an app gets as the anchor of its menu or window: the middle of the icon's plate, on its lower edge, so a menu
/// that hangs from the point opens under the bar. Screen pixels.
pub fn anchor_of(plate: Rect) -> (i32, i32) {
    ((plate.left + plate.right) / 2, plate.bottom)
}

/// The point an app gets as the anchor of its menu or window (`wParam` of a version 4 callback): the icon's horizontal centre
/// on the **bottom edge of the bar** (`bar_bottom`), not of the plate. The taskbar is reported at the top
/// (`ABM_GETTASKBARPOS`), so an app that centres its menu on the point or hangs it from it opens it just below the bar, under
/// the icon. Screen pixels.
pub fn app_anchor(plate: Rect, bar_bottom: i32) -> (i32, i32) {
    ((plate.left + plate.right) / 2, bar_bottom)
}

/// What a change of hover asks.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Hover {
    /// `(icon index, events)` to post, in order.
    pub send: Vec<(usize, Vec<u32>)>,
    /// The pointer rests on an icon: arm the dwell timer (`NIN_POPUPOPEN` or the tooltip come when it fires).
    pub dwell: bool,
}

/// What the dwell timer asks.
#[derive(Debug, PartialEq, Eq)]
pub enum Dwell {
    None,
    /// A version 4 icon that draws its own pop-up: send it these events.
    Popup(usize, Vec<u32>),
    /// Show the tip of this icon under it.
    Tip(usize),
}

/// What the pointer did on the icons, remembered between events: the icon it is on, the one owed `NIN_POPUPCLOSE`, the last
/// left click (for the double click).
#[derive(Debug, Default)]
pub struct Gestures {
    hover: Option<IconKey>,
    popup_open: Option<IconKey>,
    last_click: Option<(IconKey, u32)>,
}

impl Gestures {
    fn index(icons: &[IconView], key: &IconKey) -> Option<usize> {
        icons.iter().position(|v| v.key == *key)
    }

    /// The icon the pointer is on, as an index of `icons`.
    pub fn hovered(&self, icons: &[IconView]) -> Option<usize> {
        self.hover.as_ref().and_then(|k| Self::index(icons, k))
    }

    /// Whether the pointer is already on icon `on` of `icons` (`None`: on none): a move to it is no news.
    pub fn is_on(&self, icons: &[IconView], on: Option<usize>) -> bool {
        self.hover == on.and_then(|i| icons.get(i)).map(|v| v.key.clone())
    }

    /// The pointer is now on icon `to` of `icons`, or on none: the old icon is done with (`NIN_POPUPCLOSE` when it was sent
    /// `NIN_POPUPOPEN`), the new one gets `WM_MOUSEMOVE`.
    pub fn hover_to(&mut self, icons: &[IconView], to: Option<usize>) -> Hover {
        let key = to.and_then(|i| icons.get(i)).map(|v| v.key.clone());
        if key == self.hover {
            return Hover::default();
        }
        let mut send = Vec::new();
        if let Some(i) = self.popup_open.take().and_then(|k| Self::index(icons, &k)) {
            send.push((i, vec![NIN_POPUPCLOSE]));
        }
        let on = key.as_ref().and_then(|k| Self::index(icons, k));
        self.hover = key;
        if let Some(i) = on {
            send.push((i, vec![WM_MOUSEMOVE]));
        }
        Hover {
            send,
            dwell: on.is_some(),
        }
    }

    /// The pointer rested on its icon: a version 4 icon that draws its own tip is sent `NIN_POPUPOPEN` (once); any other with
    /// a tip gets ours.
    pub fn dwell(&mut self, icons: &[IconView]) -> Dwell {
        let Some(i) = self.hovered(icons) else {
            return Dwell::None;
        };
        let v = &icons[i];
        if wants_popup_events(v.version, v.show_tip) {
            if self.popup_open.is_some() {
                return Dwell::None;
            }
            self.popup_open = Some(v.key.clone());
            Dwell::Popup(i, vec![NIN_POPUPOPEN])
        } else if v.tip.trim().is_empty() {
            Dwell::None
        } else {
            Dwell::Tip(i)
        }
    }

    /// The release of a click on icon `i`: the events to post (`None`: no such icon). `now` and `double_click_ms` are the
    /// clocks of the system; the second left click on the same icon within the time is a double click.
    pub fn click(
        &mut self,
        icons: &[IconView],
        i: usize,
        primary: bool,
        now: u32,
        double_click_ms: u32,
    ) -> Option<Vec<u32>> {
        let v = icons.get(i)?;
        let double = primary
            && self
                .last_click
                .as_ref()
                .is_some_and(|(k, at)| *k == v.key && now.wrapping_sub(*at) <= double_click_ms);
        let events = click_events(
            v.version,
            if primary { Button::Left } else { Button::Right },
            double,
        );
        self.last_click = primary.then(|| (v.key.clone(), now));
        // The app's own pop-up goes when its menu or window opens: nobody takes it down.
        self.popup_open = None;
        Some(events)
    }

    /// The pointer left the bar, or the icons went away: the same as moving off the icons.
    pub fn leave(&mut self, icons: &[IconView]) -> Hover {
        self.hover_to(icons, None)
    }
}

#[cfg(test)]
mod tests;
