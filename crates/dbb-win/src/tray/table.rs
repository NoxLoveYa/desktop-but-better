//! The icon table the host keeps (what `Shell_NotifyIcon` calls mean) and the documented `uCallbackMessage` encoding.
//! Pure: packets in, state and outcomes out.

use super::payload::{
    Nid, Packet, NIF_GUID, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_STATE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NIM_SETFOCUS, NIM_SETVERSION,
};
use std::collections::HashMap;

/// Hostile senders can add icons without end; the table is bounded.
pub const MAX_ICONS: usize = 4096;

pub const NOTIFYICON_VERSION: u32 = 3;
pub const NOTIFYICON_VERSION_4: u32 = 4;

/// `dwState` bits (`NIS_*`): the icon is not shown; the icon handle is shared with the app (not ours to free).
pub const NIS_HIDDEN: u32 = 0x1;
pub const NIS_SHAREDICON: u32 = 0x2;

/// Events of the callback message (`WM_*` mouse messages, and `NIN_*` for version 3 and above).
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_LBUTTONDBLCLK: u32 = 0x0203;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_CONTEXTMENU: u32 = 0x007B;
const WM_USER: u32 = 0x0400;
pub const NIN_SELECT: u32 = WM_USER;
pub const NIN_KEYSELECT: u32 = WM_USER + 1;
pub const NIN_POPUPOPEN: u32 = WM_USER + 6;
pub const NIN_POPUPCLOSE: u32 = WM_USER + 7;

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum IconKey {
    Id { hwnd: isize, uid: u32 },
    Guid([u8; 16]),
}

/// An icon is keyed by its GUID when the call carries `NIF_GUID` with a non-zero GUID, else by `(hWnd, uID)`.
pub fn key_of(nid: &Nid) -> IconKey {
    match nid.guid {
        Some(g) if nid.flags & NIF_GUID != 0 && g != [0; 16] => IconKey::Guid(g),
        _ => IconKey::Id { hwnd: nid.hwnd, uid: nid.uid },
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Icon {
    pub key: IconKey,
    pub hwnd: isize,
    pub uid: u32,
    /// 0 until `NIM_SETVERSION`.
    pub version: u32,
    pub callback_msg: u32,
    pub hicon: isize,
    pub tip: String,
    pub state: u32,
    /// The app asked for the standard tooltip (`NIF_SHOWTIP`). Version 4 apps that do not draw their own tip through
    /// `NIN_POPUPOPEN`; the last call that carried `NIF_TIP` or `NIF_SHOWTIP` decides [U: the shell keeps no such
    /// documented state across calls].
    pub show_tip: bool,
    /// Order of the first add: icons show in the order apps added them.
    pub seq: u64,
}

impl Icon {
    /// `NIS_HIDDEN`: the app keeps the icon out of the notification area.
    pub fn hidden(&self) -> bool {
        self.state & NIS_HIDDEN != 0
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Added,
    Modified,
    Deleted,
    Focus,
    VersionSet(u32),
    /// `NIM_ADD` of an icon that exists (explorer refuses it too).
    DuplicateAdd,
    /// `NIM_MODIFY`, `NIM_DELETE`, `NIM_SETFOCUS` or `NIM_SETVERSION` of an icon we do not know (explorer may).
    UnknownIcon,
    /// `NIM_SETVERSION` with a version other than 0, 3, 4.
    BadVersion(u32),
    TableFull,
}

#[derive(Default)]
pub struct IconTable {
    icons: HashMap<IconKey, Icon>,
    next_seq: u64,
}

/// Apply the fields the call's flags select to `icon` (`NIM_ADD` and `NIM_MODIFY` share this).
fn merge(icon: &mut Icon, nid: &Nid) {
    icon.hwnd = nid.hwnd;
    icon.uid = nid.uid;
    if nid.flags & NIF_MESSAGE != 0 {
        icon.callback_msg = nid.callback_msg;
    }
    if nid.flags & NIF_ICON != 0 {
        icon.hicon = nid.hicon;
    }
    if nid.flags & NIF_TIP != 0 {
        icon.tip = nid.tip.clone();
    }
    if nid.flags & (NIF_TIP | NIF_SHOWTIP) != 0 {
        icon.show_tip = nid.flags & NIF_SHOWTIP != 0;
    }
    // Only the bits named by the mask change; the mask exists from V2.
    if nid.flags & NIF_STATE != 0 {
        icon.state = (icon.state & !nid.state_mask) | (nid.state & nid.state_mask);
    }
}

impl IconTable {
    pub fn apply(&mut self, p: &Packet) -> Outcome {
        let key = key_of(&p.nid);
        match p.message {
            NIM_ADD => {
                if self.icons.contains_key(&key) {
                    return Outcome::DuplicateAdd;
                }
                if self.icons.len() >= MAX_ICONS {
                    return Outcome::TableFull;
                }
                self.next_seq += 1;
                let mut icon = Icon {
                    key: key.clone(),
                    hwnd: 0,
                    uid: 0,
                    version: 0,
                    callback_msg: 0,
                    hicon: 0,
                    tip: String::new(),
                    state: 0,
                    show_tip: false,
                    seq: self.next_seq,
                };
                merge(&mut icon, &p.nid);
                self.icons.insert(key, icon);
                Outcome::Added
            }
            NIM_MODIFY => match self.icons.get_mut(&key) {
                Some(icon) => {
                    merge(icon, &p.nid);
                    Outcome::Modified
                }
                None => Outcome::UnknownIcon,
            },
            NIM_DELETE => match self.icons.remove(&key) {
                Some(_) => Outcome::Deleted,
                None => Outcome::UnknownIcon,
            },
            NIM_SETFOCUS => {
                if self.icons.contains_key(&key) {
                    Outcome::Focus
                } else {
                    Outcome::UnknownIcon
                }
            }
            NIM_SETVERSION => {
                let v = p.nid.version_or_timeout;
                match self.icons.get_mut(&key) {
                    None => Outcome::UnknownIcon,
                    Some(_) if !matches!(v, 0 | NOTIFYICON_VERSION | NOTIFYICON_VERSION_4) => Outcome::BadVersion(v),
                    Some(icon) => {
                        icon.version = v;
                        Outcome::VersionSet(v)
                    }
                }
            }
            _ => Outcome::UnknownIcon,
        }
    }

    pub fn get(&self, key: &IconKey) -> Option<&Icon> {
        self.icons.get(key)
    }

    pub fn len(&self) -> usize {
        self.icons.len()
    }

    pub fn is_empty(&self) -> bool {
        self.icons.is_empty()
    }

    /// Icons in a stable order (by window, then id).
    pub fn sorted(&self) -> Vec<&Icon> {
        let mut v: Vec<&Icon> = self.icons.values().collect();
        v.sort_by_key(|i| (i.hwnd, i.uid));
        v
    }

    /// Icons in the order apps added them (the order the notification area shows them in).
    pub fn ordered(&self) -> Vec<&Icon> {
        let mut v: Vec<&Icon> = self.icons.values().collect();
        v.sort_by_key(|i| i.seq);
        v
    }

    /// The icons that are shown: [`ordered`](Self::ordered) without `NIS_HIDDEN` ones.
    pub fn visible(&self) -> Vec<&Icon> {
        let mut v = self.ordered();
        v.retain(|i| !i.hidden());
        v
    }

    /// Removes the icons of window `hwnd` (an app that went away without `NIM_DELETE`). Returns how many.
    pub fn remove_window(&mut self, hwnd: isize) -> usize {
        self.retain(|i| i.hwnd != hwnd)
    }

    /// Keeps the icons `keep` says yes to. Returns how many were removed.
    pub fn retain(&mut self, mut keep: impl FnMut(&Icon) -> bool) -> usize {
        let before = self.icons.len();
        self.icons.retain(|_, i| keep(i));
        before - self.icons.len()
    }

    /// The distinct window handles of the icons, sorted.
    pub fn windows(&self) -> Vec<isize> {
        let mut v: Vec<isize> = self.icons.values().map(|i| i.hwnd).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

/// `(wParam, lParam)` of the callback message for `event` on icon `uid`, `(x, y)` the screen anchor.
/// Version 0 to 3 [documented, Shell_NotifyIcon / NOTIFYICONDATA `uCallbackMessage`]: `wParam` = icon id,
/// `lParam` = event. Version 4: `wParam` = `MAKEWPARAM(x, y)`, `lParam` = `MAKELPARAM(event, id)`.
pub fn callback_params(version: u32, event: u32, uid: u32, x: i32, y: i32) -> (usize, isize) {
    if version >= NOTIFYICON_VERSION_4 {
        let wp = (u32::from(y as i16 as u16) << 16) | u32::from(x as i16 as u16);
        let lp = ((uid & 0xFFFF) << 16) | (event & 0xFFFF);
        (wp as usize, lp as i32 as isize)
    } else {
        (uid as usize, event as isize)
    }
}

/// A mouse button of a click on a tray icon.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Button {
    Left,
    Right,
}

/// How a click reaches the app: the callback events to post, in order, for a *release* on an icon.
///
/// Version 0 to 3 (the mouse messages themselves): left = `WM_LBUTTONDOWN`, `WM_LBUTTONUP`; the second click of a double
/// click = `WM_LBUTTONDBLCLK`, `WM_LBUTTONUP`; right = `WM_RBUTTONDOWN`, `WM_RBUTTONUP`. Version 4 [documented,
/// NOTIFYICONDATA `uVersion`]: left = `NIN_SELECT`, right = `WM_CONTEXTMENU`, and no double click event [U: whether the
/// shell also sends the raw mouse messages to a version 4 icon is not documented; we send only what the page lists].
pub fn click_events(version: u32, button: Button, double: bool) -> Vec<u32> {
    match (version >= NOTIFYICON_VERSION_4, button, double) {
        (true, Button::Left, _) => vec![NIN_SELECT],
        (true, Button::Right, _) => vec![WM_CONTEXTMENU],
        (false, Button::Left, false) => vec![WM_LBUTTONDOWN, WM_LBUTTONUP],
        (false, Button::Left, true) => vec![WM_LBUTTONDBLCLK, WM_LBUTTONUP],
        (false, Button::Right, _) => vec![WM_RBUTTONDOWN, WM_RBUTTONUP],
    }
}

/// The events of a key on the focused icon: Enter or Space selects (`NIN_KEYSELECT` for version 4, a left click before),
/// the menu key opens the icon's menu (`WM_CONTEXTMENU` for version 4, a right click before).
pub fn key_events(version: u32, button: Button) -> Vec<u32> {
    match (version >= NOTIFYICON_VERSION_4, button) {
        (true, Button::Left) => vec![NIN_KEYSELECT],
        (_, b) => click_events(version, b, false),
    }
}

/// Whether a hover should also send `NIN_POPUPOPEN` after a short dwell (and `NIN_POPUPCLOSE` when it ends): a version 4
/// icon that did not ask for the standard tooltip (`NIF_SHOWTIP`) draws its own pop-up on it.
pub fn wants_popup_events(version: u32, show_tip: bool) -> bool {
    version >= NOTIFYICON_VERSION_4 && !show_tip
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tray::payload::synth::{build, Spec};
    use crate::tray::payload::{parse, Tier, NIF_INFO};

    fn packet(message: u32, f: impl FnOnce(&mut Spec)) -> Packet {
        let mut s = Spec { message, ..Spec::default() };
        f(&mut s);
        parse(&build(&s)).unwrap()
    }

    #[test]
    fn add_modify_delete() {
        let mut t = IconTable::default();
        assert_eq!(t.apply(&packet(NIM_ADD, |_| {})), Outcome::Added);
        assert_eq!(t.apply(&packet(NIM_ADD, |_| {})), Outcome::DuplicateAdd);
        assert_eq!(t.len(), 1);
        // Modify with only NIF_TIP changes only the tip.
        let m = packet(NIM_MODIFY, |s| {
            s.flags = NIF_TIP;
            s.tip = "new".into();
            s.callback_msg = 0x999;
            s.hicon = 5;
        });
        assert_eq!(t.apply(&m), Outcome::Modified);
        let icon = t.get(&key_of(&m.nid)).unwrap();
        assert_eq!((icon.tip.as_str(), icon.callback_msg, icon.hicon), ("new", 0x401, 0x30ABC));
        // Modify with NIF_ICON | NIF_MESSAGE changes those.
        let m2 = packet(NIM_MODIFY, |s| {
            s.flags = NIF_ICON | NIF_MESSAGE;
            s.callback_msg = 0x999;
            s.hicon = 5;
        });
        t.apply(&m2);
        let icon = t.get(&key_of(&m2.nid)).unwrap();
        assert_eq!((icon.tip.as_str(), icon.callback_msg, icon.hicon), ("new", 0x999, 5));
        assert_eq!(t.apply(&packet(NIM_DELETE, |_| {})), Outcome::Deleted);
        assert_eq!(t.apply(&packet(NIM_DELETE, |_| {})), Outcome::UnknownIcon);
        assert_eq!(t.len(), 0);
    }

    #[test]
    fn modify_of_an_unknown_icon_and_other_ids() {
        let mut t = IconTable::default();
        assert_eq!(t.apply(&packet(NIM_MODIFY, |_| {})), Outcome::UnknownIcon);
        t.apply(&packet(NIM_ADD, |s| s.uid = 1));
        t.apply(&packet(NIM_ADD, |s| s.uid = 2));
        t.apply(&packet(NIM_ADD, |s| {
            s.uid = 1;
            s.hwnd = 99;
        }));
        assert_eq!(t.len(), 3, "the key is (hwnd, uid)");
    }

    #[test]
    fn state_changes_only_the_masked_bits() {
        let mut t = IconTable::default();
        let add = packet(NIM_ADD, |s| {
            s.flags = NIF_STATE | NIF_MESSAGE;
            s.state = 0b11;
            s.state_mask = 0b11;
        });
        t.apply(&add);
        let m = packet(NIM_MODIFY, |s| {
            s.flags = NIF_STATE;
            s.state = 0b00;
            s.state_mask = 0b10;
        });
        t.apply(&m);
        assert_eq!(t.get(&key_of(&m.nid)).unwrap().state, 0b01);
        // V1 has no state: the field reads as zero with a zero mask, nothing changes.
        let v1 = packet(NIM_MODIFY, |s| {
            s.tier = Tier::V1;
            s.flags = NIF_STATE;
        });
        t.apply(&v1);
        assert_eq!(t.get(&key_of(&v1.nid)).unwrap().state, 0b01);
    }

    #[test]
    fn guid_key_wins_only_with_the_flag_and_a_non_zero_guid() {
        let g = packet(NIM_ADD, |s| {
            s.flags = NIF_GUID | NIF_ICON;
            s.guid = [3; 16];
        });
        assert_eq!(key_of(&g.nid), IconKey::Guid([3; 16]));
        let no_flag = packet(NIM_ADD, |s| s.guid = [3; 16]);
        assert!(matches!(key_of(&no_flag.nid), IconKey::Id { .. }));
        let zero = packet(NIM_ADD, |s| s.flags = NIF_GUID);
        assert!(matches!(key_of(&zero.nid), IconKey::Id { .. }));
        // The same icon under another hwnd (an app restarted) is still the one icon.
        let mut t = IconTable::default();
        t.apply(&g);
        let g2 = packet(NIM_ADD, |s| {
            s.flags = NIF_GUID | NIF_ICON;
            s.guid = [3; 16];
            s.hwnd = 1234;
        });
        assert_eq!(t.apply(&g2), Outcome::DuplicateAdd);
    }

    #[test]
    fn set_version_accepts_0_3_4_and_refuses_the_rest() {
        let mut t = IconTable::default();
        let add = packet(NIM_ADD, |_| {});
        t.apply(&add);
        for (v, want) in [
            (4, Outcome::VersionSet(4)),
            (3, Outcome::VersionSet(3)),
            (0, Outcome::VersionSet(0)),
            (1, Outcome::BadVersion(1)),
            (5, Outcome::BadVersion(5)),
            (u32::MAX, Outcome::BadVersion(u32::MAX)),
        ] {
            let p = packet(NIM_SETVERSION, |s| s.version_or_timeout = v);
            assert_eq!(t.apply(&p), want);
        }
        t.apply(&packet(NIM_SETVERSION, |s| s.version_or_timeout = 4));
        assert_eq!(t.get(&key_of(&add.nid)).unwrap().version, 4);
        assert_eq!(t.apply(&packet(NIM_SETVERSION, |s| {
            s.uid = 77;
            s.version_or_timeout = 4;
        })), Outcome::UnknownIcon);
    }

    #[test]
    fn setfocus_and_a_balloon_leave_the_table_alone() {
        let mut t = IconTable::default();
        let add = packet(NIM_ADD, |_| {});
        t.apply(&add);
        let before = t.get(&key_of(&add.nid)).unwrap().clone();
        assert_eq!(t.apply(&packet(NIM_SETFOCUS, |_| {})), Outcome::Focus);
        let balloon = packet(NIM_MODIFY, |s| {
            s.flags = NIF_INFO;
            s.info = "hello".into();
        });
        t.apply(&balloon);
        assert_eq!(t.get(&key_of(&add.nid)).unwrap(), &before);
    }

    #[test]
    fn the_table_is_bounded() {
        let mut t = IconTable::default();
        for i in 0..MAX_ICONS as u32 {
            assert_eq!(t.apply(&packet(NIM_ADD, |s| s.uid = i)), Outcome::Added);
        }
        assert_eq!(t.apply(&packet(NIM_ADD, |s| s.uid = u32::MAX)), Outcome::TableFull);
        // A delete makes room again.
        t.apply(&packet(NIM_DELETE, |s| s.uid = 0));
        assert_eq!(t.apply(&packet(NIM_ADD, |s| s.uid = u32::MAX)), Outcome::Added);
    }

    #[test]
    fn an_icon_remembers_its_order_and_a_hidden_state_leaves_the_visible_list() {
        let mut t = IconTable::default();
        for (uid, hidden) in [(5u32, false), (2, true), (9, false)] {
            t.apply(&packet(NIM_ADD, |s| {
                s.uid = uid;
                s.flags = NIF_MESSAGE | NIF_STATE;
                s.state = if hidden { NIS_HIDDEN } else { 0 };
                s.state_mask = NIS_HIDDEN;
            }));
        }
        assert_eq!(t.ordered().iter().map(|i| i.uid).collect::<Vec<_>>(), [5, 2, 9], "the order of the adds, not the ids");
        assert_eq!(t.visible().iter().map(|i| i.uid).collect::<Vec<_>>(), [5, 9]);
        // The app shows the hidden one later, and hides another: the order does not change.
        t.apply(&packet(NIM_MODIFY, |s| {
            s.uid = 2;
            s.flags = NIF_STATE;
            s.state = 0;
            s.state_mask = NIS_HIDDEN;
        }));
        t.apply(&packet(NIM_MODIFY, |s| {
            s.uid = 5;
            s.flags = NIF_STATE;
            s.state = NIS_HIDDEN;
            s.state_mask = NIS_HIDDEN;
        }));
        assert_eq!(t.visible().iter().map(|i| i.uid).collect::<Vec<_>>(), [2, 9]);
        assert_eq!(t.len(), 3);
        // A delete and a new add: the new one is last.
        t.apply(&packet(NIM_DELETE, |s| s.uid = 2));
        t.apply(&packet(NIM_ADD, |s| s.uid = 2));
        assert_eq!(t.ordered().iter().map(|i| i.uid).collect::<Vec<_>>(), [5, 9, 2]);
    }

    #[test]
    fn a_window_that_went_away_takes_its_icons_with_it() {
        let mut t = IconTable::default();
        for (hwnd, uid) in [(10isize, 1u32), (10, 2), (20, 1), (30, 1)] {
            t.apply(&packet(NIM_ADD, |s| {
                s.hwnd = hwnd;
                s.uid = uid;
            }));
        }
        assert_eq!(t.windows(), [10, 20, 30]);
        assert_eq!(t.remove_window(10), 2);
        assert_eq!(t.remove_window(10), 0);
        assert_eq!(t.windows(), [20, 30]);
        // `retain` with a liveness test (the shell asks `IsWindow`).
        assert_eq!(t.retain(|i| i.hwnd != 30), 1);
        assert_eq!(t.len(), 1);
        assert!(!t.is_empty());
        assert_eq!(t.retain(|_| false), 1);
        assert!(t.is_empty());
    }

    #[test]
    fn the_standard_tooltip_follows_the_last_call_that_spoke_of_tips() {
        let mut t = IconTable::default();
        let add = packet(NIM_ADD, |s| s.flags = NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP);
        t.apply(&add);
        let key = key_of(&add.nid);
        assert!(t.get(&key).unwrap().show_tip);
        // A modify of only the icon does not speak of tips: unchanged.
        t.apply(&packet(NIM_MODIFY, |s| s.flags = NIF_ICON));
        assert!(t.get(&key).unwrap().show_tip);
        // A modify with a tip and no `NIF_SHOWTIP`: the app draws its own now.
        t.apply(&packet(NIM_MODIFY, |s| s.flags = NIF_TIP));
        assert!(!t.get(&key).unwrap().show_tip);
    }

    #[test]
    fn click_events_by_version_and_button() {
        for v in [0, 3] {
            assert_eq!(click_events(v, Button::Left, false), [WM_LBUTTONDOWN, WM_LBUTTONUP]);
            assert_eq!(click_events(v, Button::Left, true), [WM_LBUTTONDBLCLK, WM_LBUTTONUP]);
            assert_eq!(click_events(v, Button::Right, false), [WM_RBUTTONDOWN, WM_RBUTTONUP]);
        }
        assert_eq!(click_events(4, Button::Left, false), [NIN_SELECT]);
        assert_eq!(click_events(4, Button::Left, true), [NIN_SELECT], "version 4 has no double click event");
        assert_eq!(click_events(4, Button::Right, false), [WM_CONTEXTMENU]);
        assert_eq!(key_events(4, Button::Left), [NIN_KEYSELECT]);
        assert_eq!(key_events(4, Button::Right), [WM_CONTEXTMENU]);
        assert_eq!(key_events(0, Button::Left), [WM_LBUTTONDOWN, WM_LBUTTONUP]);
        assert_eq!(key_events(3, Button::Right), [WM_RBUTTONDOWN, WM_RBUTTONUP]);
    }

    #[test]
    fn popup_events_only_for_version_4_icons_that_draw_their_own_tip() {
        assert!(wants_popup_events(4, false));
        assert!(!wants_popup_events(4, true), "the standard tooltip was asked for");
        assert!(!wants_popup_events(3, false) && !wants_popup_events(0, false));
    }

    #[test]
    fn callback_versions_0_to_3() {
        for v in [0, 3] {
            assert_eq!(callback_params(v, WM_LBUTTONUP, 7, 100, 200), (7, WM_LBUTTONUP as isize));
        }
        assert_eq!(callback_params(3, NIN_SELECT, 70000, 0, 0), (70000, NIN_SELECT as isize));
    }

    #[test]
    fn callback_version_4_packs_event_id_and_anchor() {
        let (wp, lp) = callback_params(4, WM_CONTEXTMENU, 7, 1500, 1040);
        assert_eq!(wp & 0xFFFF, 1500);
        assert_eq!(wp >> 16, 1040);
        assert_eq!(lp & 0xFFFF, WM_CONTEXTMENU as isize);
        assert_eq!((lp >> 16) & 0xFFFF, 7);
        // Negative anchor (a monitor left of the primary): the low word is the 16-bit two's complement.
        let (wp, _) = callback_params(4, NIN_SELECT, 1, -2560, -5);
        assert_eq!(wp & 0xFFFF, (-2560i16) as u16 as usize);
        assert_eq!(wp >> 16, (-5i16) as u16 as usize);
        // An id of 0x8000 or more makes the dword negative as a signed LPARAM, like MAKELPARAM.
        let (_, lp) = callback_params(4, NIN_POPUPOPEN, 0xFFFF, 0, 0);
        assert_eq!(lp, ((0xFFFFu32 << 16) | NIN_POPUPOPEN) as i32 as isize);
        // Only the low 16 bits of the id and the event are sent.
        let (_, lp) = callback_params(4, 0x1_0000 | WM_MOUSEMOVE, 0x1_0003, 0, 0);
        assert_eq!(lp, ((3u32 << 16) | WM_MOUSEMOVE) as isize);
    }
}
