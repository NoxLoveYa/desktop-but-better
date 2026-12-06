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
mod tests {
    use super::*;
    use dbb_win::tray::table::{
        NIN_SELECT, WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_RBUTTONDOWN,
        WM_RBUTTONUP,
    };

    const C: i32 = 30; // chevron plate
    const I: i32 = 32; // icon plate
    const M: i32 = 30; // "more" plate

    fn icon(uid: u32, version: u32, show_tip: bool) -> IconView {
        IconView {
            key: IconKey::Id {
                hwnd: 0x100 + uid as isize,
                uid,
            },
            hwnd: 0x100 + uid as isize,
            uid,
            version,
            callback_msg: 0x400 + uid,
            tip: format!("App {uid}"),
            show_tip,
            image: None,
            pid: 4000 + uid,
        }
    }

    fn three() -> Vec<IconView> {
        vec![icon(1, 0, false), icon(2, 4, false), icon(3, 4, true)]
    }

    #[test]
    fn collapsed_shows_only_the_chevron_and_nothing_at_all_when_it_does_not_fit() {
        assert_eq!(
            fit(500, C, I, M, 5, false),
            Some(Fit {
                shown: 0,
                more: false
            })
        );
        assert_eq!(
            fit(C, C, I, M, 5, false),
            Some(Fit {
                shown: 0,
                more: false
            }),
            "exactly the chevron"
        );
        assert_eq!(fit(C - 1, C, I, M, 5, false), None);
        assert_eq!(fit(C - 1, C, I, M, 5, true), None);
        assert_eq!(fit(0, C, I, M, 5, true), None);
    }

    #[test]
    fn expanded_shows_every_icon_that_fits_after_the_chevron() {
        assert_eq!(
            fit(C + 3 * I, C, I, M, 3, true),
            Some(Fit {
                shown: 3,
                more: false
            }),
            "an exact fit needs no more item"
        );
        assert_eq!(
            fit(2000, C, I, M, 3, true),
            Some(Fit {
                shown: 3,
                more: false
            })
        );
        assert_eq!(
            fit(2000, C, I, M, 0, true),
            Some(Fit {
                shown: 0,
                more: false
            }),
            "no icons: the chevron alone"
        );
        let f = fit(C + 3 * I, C, I, M, 3, true).unwrap();
        assert_eq!(f.width(C, I, M), C + 3 * I);
    }

    #[test]
    fn too_narrow_a_row_keeps_the_first_icons_and_adds_the_more_item() {
        // Five icons, room for the chevron, the more item and two icons.
        let room = C + M + 2 * I;
        let f = fit(room, C, I, M, 5, true).unwrap();
        assert_eq!(
            f,
            Fit {
                shown: 2,
                more: true
            }
        );
        assert!(f.width(C, I, M) <= room);
        // One pixel short of the second icon: one icon.
        assert_eq!(
            fit(room - 1, C, I, M, 5, true),
            Some(Fit {
                shown: 1,
                more: true
            })
        );
        // Room for the more item only: no icon, the more item is still the way to the popover.
        assert_eq!(
            fit(C + M, C, I, M, 5, true),
            Some(Fit {
                shown: 0,
                more: true
            })
        );
        // Not even that: the chevron alone.
        assert_eq!(
            fit(C + M - 1, C, I, M, 5, true),
            Some(Fit {
                shown: 0,
                more: false
            })
        );
        // Whatever the room, what is placed never exceeds it.
        for room in C..C + 400 {
            for n in 0..40 {
                let f = fit(room, C, I, M, n, true).unwrap();
                assert!(
                    f.width(C, I, M) <= room.max(C),
                    "room {room}, {n} icons: {f:?}"
                );
                assert!(f.shown <= n.min(MAX_INLINE));
            }
        }
    }

    #[test]
    fn more_icons_than_the_window_has_slots_for_leave_the_rest_to_the_popover() {
        let f = fit(100_000, C, I, M, MAX_INLINE + 5, true).unwrap();
        assert_eq!(
            f,
            Fit {
                shown: MAX_INLINE,
                more: true
            }
        );
        assert_eq!(
            fit(100_000, C, I, M, MAX_INLINE, true),
            Some(Fit {
                shown: MAX_INLINE,
                more: false
            })
        );
    }

    #[test]
    fn the_anchor_is_the_middle_of_the_plate_on_its_lower_edge() {
        assert_eq!(
            anchor_of(Rect {
                left: 1000,
                top: 2,
                right: 1032,
                bottom: 35
            }),
            (1016, 35)
        );
        // A monitor left of the primary: negative stays negative.
        assert_eq!(
            anchor_of(Rect {
                left: -400,
                top: 2,
                right: -368,
                bottom: 35
            }),
            (-384, 35)
        );
    }

    #[test]
    fn entering_an_icon_sends_a_mouse_move_and_leaving_it_sends_nothing_for_an_old_icon() {
        let icons = three();
        let mut g = Gestures::default();
        let h = g.hover_to(&icons, Some(0));
        assert_eq!(
            h,
            Hover {
                send: vec![(0, vec![WM_MOUSEMOVE])],
                dwell: true
            }
        );
        assert_eq!(
            g.hover_to(&icons, Some(0)),
            Hover::default(),
            "the same icon again is not news"
        );
        assert_eq!(g.hovered(&icons), Some(0));
        let off = g.hover_to(&icons, None);
        assert_eq!(
            off,
            Hover {
                send: vec![],
                dwell: false
            }
        );
        assert_eq!(g.hovered(&icons), None);
        assert_eq!(g.leave(&icons), Hover::default());
    }

    #[test]
    fn a_version_4_icon_with_its_own_tip_gets_popup_open_once_and_popup_close_when_the_pointer_leaves(
    ) {
        let icons = three();
        let mut g = Gestures::default();
        g.hover_to(&icons, Some(1));
        assert_eq!(g.dwell(&icons), Dwell::Popup(1, vec![NIN_POPUPOPEN]));
        assert_eq!(g.dwell(&icons), Dwell::None, "once");
        // Moving to the next icon closes it first, then moves.
        let h = g.hover_to(&icons, Some(0));
        assert_eq!(h.send, [(1, vec![NIN_POPUPCLOSE]), (0, vec![WM_MOUSEMOVE])]);
        // Leaving with none open sends no close.
        assert!(g.leave(&icons).send.is_empty());
    }

    #[test]
    fn an_icon_that_wants_the_standard_tip_or_is_old_gets_our_tip_after_the_dwell() {
        let icons = three();
        let mut g = Gestures::default();
        g.hover_to(&icons, Some(0));
        assert_eq!(g.dwell(&icons), Dwell::Tip(0), "version 0");
        g.hover_to(&icons, Some(2));
        assert_eq!(g.dwell(&icons), Dwell::Tip(2), "version 4 with NIF_SHOWTIP");
        assert_eq!(
            g.dwell(&icons),
            Dwell::Tip(2),
            "asking again shows the same tip again (the caller hides and shows)"
        );
        // No tip text: nothing to show.
        let mut blank = three();
        blank[0].tip = "  \n ".into();
        let mut g = Gestures::default();
        g.hover_to(&blank, Some(0));
        assert_eq!(g.dwell(&blank), Dwell::None);
        // The pointer is on no icon: nothing.
        assert_eq!(Gestures::default().dwell(&icons), Dwell::None);
    }

    #[test]
    fn a_click_sends_the_version_s_events_and_the_double_click_rule_is_the_popovers() {
        let icons = three();
        let mut g = Gestures::default();
        assert_eq!(
            g.click(&icons, 0, true, 10_000, 500),
            Some(vec![WM_LBUTTONDOWN, WM_LBUTTONUP])
        );
        assert_eq!(
            g.click(&icons, 0, true, 10_300, 500),
            Some(vec![WM_LBUTTONDBLCLK, WM_LBUTTONUP]),
            "within the time, same icon"
        );
        assert_eq!(
            g.click(&icons, 0, true, 11_000, 500),
            Some(vec![WM_LBUTTONDOWN, WM_LBUTTONUP]),
            "too late"
        );
        assert_eq!(
            g.click(&icons, 1, true, 11_100, 500),
            Some(vec![WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT]),
            "another icon"
        );
        assert_eq!(
            g.click(&icons, 1, false, 11_150, 500),
            Some(vec![WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU]),
            "right: never a double"
        );
        assert_eq!(
            g.click(&icons, 1, true, 11_200, 500),
            Some(vec![WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT]),
            "the right click was no left one"
        );
        assert_eq!(g.click(&icons, 9, true, 0, 500), None, "no such icon");
        // The clock wrapping around is no double click.
        let mut w = Gestures::default();
        w.click(&icons, 0, true, u32::MAX - 100, 500);
        assert_eq!(
            w.click(&icons, 0, true, 50, 500),
            Some(vec![WM_LBUTTONDBLCLK, WM_LBUTTONUP]),
            "151 ms apart across the wrap"
        );
    }

    #[test]
    fn a_click_forgets_the_open_popup_so_nobody_closes_a_pop_up_the_app_replaced() {
        let icons = three();
        let mut g = Gestures::default();
        g.hover_to(&icons, Some(1));
        g.dwell(&icons);
        g.click(&icons, 1, false, 5, 500);
        assert!(g.hover_to(&icons, None).send.is_empty());
    }

    #[test]
    fn a_pointer_that_stays_on_a_slot_whose_icon_changed_is_on_another_icon() {
        let mut icons = three();
        let mut g = Gestures::default();
        g.hover_to(&icons, Some(1));
        assert!(g.is_on(&icons, Some(1)) && !g.is_on(&icons, Some(0)) && !g.is_on(&icons, None));
        // The first icon went: slot 1 now holds what was icon 2. The same slot is not the same icon.
        icons.remove(0);
        assert!(
            !g.is_on(&icons, Some(1)),
            "another icon under the pointer: it must be told"
        );
        let h = g.hover_to(&icons, Some(1));
        assert_eq!(
            h,
            Hover {
                send: vec![(1, vec![WM_MOUSEMOVE])],
                dwell: true
            }
        );
        assert!(
            Gestures::default().is_on(&icons, None),
            "no hover and no icon: nothing to do"
        );
    }

    #[test]
    fn the_hovered_icon_is_followed_by_its_key_when_the_list_changes() {
        let mut icons = three();
        let mut g = Gestures::default();
        g.hover_to(&icons, Some(1));
        icons.remove(0);
        assert_eq!(g.hovered(&icons), Some(0));
        icons.clear();
        assert_eq!(g.hovered(&icons), None);
    }
}
