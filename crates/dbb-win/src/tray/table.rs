//! The icon table the host keeps (what `Shell_NotifyIcon` calls mean) and the documented `uCallbackMessage` encoding.
//! Pure: packets in, state and outcomes out.

use super::payload::{
    Nid, Packet, NIF_GUID, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_STATE, NIF_TIP, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NIM_SETFOCUS, NIM_SETVERSION,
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

/// The name of a callback event for the log (`?` for one this table does not know).
pub fn event_name(event: u32) -> &'static str {
    match event {
        WM_MOUSEMOVE => "WM_MOUSEMOVE",
        WM_LBUTTONDOWN => "WM_LBUTTONDOWN",
        WM_LBUTTONUP => "WM_LBUTTONUP",
        WM_LBUTTONDBLCLK => "WM_LBUTTONDBLCLK",
        WM_RBUTTONDOWN => "WM_RBUTTONDOWN",
        WM_RBUTTONUP => "WM_RBUTTONUP",
        WM_CONTEXTMENU => "WM_CONTEXTMENU",
        NIN_SELECT => "NIN_SELECT",
        NIN_KEYSELECT => "NIN_KEYSELECT",
        NIN_POPUPOPEN => "NIN_POPUPOPEN",
        NIN_POPUPCLOSE => "NIN_POPUPCLOSE",
        _ => "?",
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum IconKey {
    Id { hwnd: isize, uid: u32 },
    Guid([u8; 16]),
}

/// An icon is keyed by its GUID when the call carries `NIF_GUID` with a non-zero GUID, else by `(hWnd, uID)`.
pub fn key_of(nid: &Nid) -> IconKey {
    match nid.guid {
        Some(g) if nid.flags & NIF_GUID != 0 && g != [0; 16] => IconKey::Guid(g),
        _ => IconKey::Id {
            hwnd: nid.hwnd,
            uid: nid.uid,
        },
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
    /// The process of the window that owns the icon (0: unknown). A call from another process is refused while this one
    /// lives ([`IconTable::apply_from`]); a call from another process takes the icon over once it is gone.
    pub owner_pid: u32,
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
    /// `NIM_MODIFY`, `NIM_DELETE` or `NIM_SETVERSION` of an icon that belongs to a process that lives, from a window of another
    /// process (a GUID taken from another app's icon): nothing changed.
    Refused,
}

#[derive(Default)]
pub struct IconTable {
    icons: HashMap<IconKey, Icon>,
    next_seq: u64,
}

/// Apply the fields the call's flags select to `icon` (`NIM_ADD` and `NIM_MODIFY` share this). `caller`: the process of the
/// call's window (0: unknown); it becomes the owner when known.
fn merge(icon: &mut Icon, nid: &Nid, caller: u32) {
    // A call without a window (a GUID call with a null `hWnd`) leaves the icon's window alone: the callbacks go there.
    if nid.hwnd != 0 {
        icon.hwnd = nid.hwnd;
    }
    icon.uid = nid.uid;
    if caller != 0 {
        icon.owner_pid = caller;
    }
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

/// A call from a window of another process than the icon's owner, while the owner lives: the icon is not the caller's. (The
/// same window, an owner we do not know, or a caller we do not know is never foreign: the key already names the window, and
/// a call whose window has no process we can read, such as a GUID call with a null `hWnd`, is not evidence of another one.)
fn foreign(icon: &Icon, nid: &Nid, caller: u32, alive: &dyn Fn(u32) -> bool) -> bool {
    caller != 0
        && icon.owner_pid != 0
        && caller != icon.owner_pid
        && nid.hwnd != icon.hwnd
        && alive(icon.owner_pid)
}

impl IconTable {
    /// [`apply_from`](Self::apply_from) with a caller we cannot tell apart (no process is checked).
    pub fn apply(&mut self, p: &Packet) -> Outcome {
        self.apply_from(p, 0, &|_| true)
    }

    /// Applies one call. `caller`: the process of the call's window (0: unknown). `alive`: whether a process still runs; it is
    /// asked only when the call comes from another process than the icon's owner.
    ///
    /// The GUID of an icon is a key any process can send, so a call that names an icon of a process that lives, from a window
    /// of another process, is [`Outcome::Refused`]. An owner that is gone gives the icon up: a `NIM_ADD` of its key replaces it
    /// (the app started again), and a `NIM_MODIFY` of it from another process takes it over.
    pub fn apply_from(&mut self, p: &Packet, caller: u32, alive: &dyn Fn(u32) -> bool) -> Outcome {
        let key = key_of(&p.nid);
        match p.message {
            NIM_ADD => {
                if let Some(old) = self.icons.get(&key) {
                    if old.owner_pid != 0 && caller != old.owner_pid && !alive(old.owner_pid) {
                        self.icons.remove(&key);
                    } else {
                        return Outcome::DuplicateAdd;
                    }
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
                    owner_pid: 0,
                };
                merge(&mut icon, &p.nid, caller);
                self.icons.insert(key, icon);
                Outcome::Added
            }
            NIM_MODIFY => match self.icons.get_mut(&key) {
                Some(icon) if foreign(icon, &p.nid, caller, alive) => Outcome::Refused,
                Some(icon) => {
                    merge(icon, &p.nid, caller);
                    Outcome::Modified
                }
                None => Outcome::UnknownIcon,
            },
            NIM_DELETE => match self.icons.get(&key) {
                Some(icon) if foreign(icon, &p.nid, caller, alive) => Outcome::Refused,
                Some(_) => {
                    self.icons.remove(&key);
                    Outcome::Deleted
                }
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
                    Some(icon) if foreign(icon, &p.nid, caller, alive) => Outcome::Refused,
                    Some(_) if !matches!(v, 0 | NOTIFYICON_VERSION | NOTIFYICON_VERSION_4) => {
                        Outcome::BadVersion(v)
                    }
                    Some(icon) => {
                        icon.version = v;
                        Outcome::VersionSet(v)
                    }
                }
            }
            _ => Outcome::UnknownIcon,
        }
    }

    /// Whether an icon is owned by process `pid`.
    pub fn owned_by(&self, pid: u32) -> bool {
        self.icons.values().any(|i| i.owner_pid == pid)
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
/// NOTIFYICONDATA `uVersion`] adds `NIN_SELECT` after a left click and `WM_CONTEXTMENU` after a right click. The shell also
/// sends the plain mouse messages to a version 4 icon (apps such as Qt's and Electron's react to `WM_LBUTTONUP`, others
/// only to `NIN_SELECT`), so a version 4 click sends both, the mouse messages first, all in the version 4 encoding. The second
/// click of a version 4 double click sends no `NIN_SELECT` (the first click's was the selection).
pub fn click_events(version: u32, button: Button, double: bool) -> Vec<u32> {
    let mut events = match (button, double) {
        (Button::Left, false) => vec![WM_LBUTTONDOWN, WM_LBUTTONUP],
        (Button::Left, true) => vec![WM_LBUTTONDBLCLK, WM_LBUTTONUP],
        (Button::Right, _) => vec![WM_RBUTTONDOWN, WM_RBUTTONUP],
    };
    if version >= NOTIFYICON_VERSION_4 {
        match button {
            // The first click of a double click already sent `NIN_SELECT`: the second one (`WM_LBUTTONDBLCLK`) sends none, or an
            // app that toggles on `NIN_SELECT` would see the double click as two selections.
            Button::Left if double => {}
            Button::Left => events.push(NIN_SELECT),
            Button::Right => events.push(WM_CONTEXTMENU),
        }
    }
    events
}

/// The events of a key on the focused icon: Enter or Space selects (`NIN_KEYSELECT` for version 4, a left click before),
/// the menu key opens the icon's menu (`WM_CONTEXTMENU` for version 4, a right click before). A key is no mouse: a version 4
/// icon gets no mouse messages.
pub fn key_events(version: u32, button: Button) -> Vec<u32> {
    match (version >= NOTIFYICON_VERSION_4, button) {
        (true, Button::Left) => vec![NIN_KEYSELECT],
        (true, Button::Right) => vec![WM_CONTEXTMENU],
        (false, b) => click_events(version, b, false),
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
        let mut s = Spec {
            message,
            ..Spec::default()
        };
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
        assert_eq!(
            (icon.tip.as_str(), icon.callback_msg, icon.hicon),
            ("new", 0x401, 0x30ABC)
        );
        // Modify with NIF_ICON | NIF_MESSAGE changes those.
        let m2 = packet(NIM_MODIFY, |s| {
            s.flags = NIF_ICON | NIF_MESSAGE;
            s.callback_msg = 0x999;
            s.hicon = 5;
        });
        t.apply(&m2);
        let icon = t.get(&key_of(&m2.nid)).unwrap();
        assert_eq!(
            (icon.tip.as_str(), icon.callback_msg, icon.hicon),
            ("new", 0x999, 5)
        );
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
        assert_eq!(
            t.apply(&packet(NIM_SETVERSION, |s| {
                s.uid = 77;
                s.version_or_timeout = 4;
            })),
            Outcome::UnknownIcon
        );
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
        assert_eq!(
            t.apply(&packet(NIM_ADD, |s| s.uid = u32::MAX)),
            Outcome::TableFull
        );
        // A delete makes room again.
        t.apply(&packet(NIM_DELETE, |s| s.uid = 0));
        assert_eq!(
            t.apply(&packet(NIM_ADD, |s| s.uid = u32::MAX)),
            Outcome::Added
        );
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
        assert_eq!(
            t.ordered().iter().map(|i| i.uid).collect::<Vec<_>>(),
            [5, 2, 9],
            "the order of the adds, not the ids"
        );
        assert_eq!(
            t.visible().iter().map(|i| i.uid).collect::<Vec<_>>(),
            [5, 9]
        );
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
        assert_eq!(
            t.visible().iter().map(|i| i.uid).collect::<Vec<_>>(),
            [2, 9]
        );
        assert_eq!(t.len(), 3);
        // A delete and a new add: the new one is last.
        t.apply(&packet(NIM_DELETE, |s| s.uid = 2));
        t.apply(&packet(NIM_ADD, |s| s.uid = 2));
        assert_eq!(
            t.ordered().iter().map(|i| i.uid).collect::<Vec<_>>(),
            [5, 9, 2]
        );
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
            assert_eq!(
                click_events(v, Button::Left, false),
                [WM_LBUTTONDOWN, WM_LBUTTONUP]
            );
            assert_eq!(
                click_events(v, Button::Left, true),
                [WM_LBUTTONDBLCLK, WM_LBUTTONUP]
            );
            assert_eq!(
                click_events(v, Button::Right, false),
                [WM_RBUTTONDOWN, WM_RBUTTONUP]
            );
        }
        // Version 4: the plain mouse messages (in the version 4 encoding), then the documented event.
        assert_eq!(
            click_events(4, Button::Left, false),
            [WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT]
        );
        // A double click is the first click (down, up, `NIN_SELECT`) and then this one: `NIN_SELECT` once, not twice.
        assert_eq!(
            click_events(4, Button::Left, true),
            [WM_LBUTTONDBLCLK, WM_LBUTTONUP]
        );
        assert_eq!(
            click_events(4, Button::Right, false),
            [WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU]
        );
        assert_eq!(
            click_events(4, Button::Right, true),
            [WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU]
        );
        // A key is no mouse.
        assert_eq!(key_events(4, Button::Left), [NIN_KEYSELECT]);
        assert_eq!(key_events(4, Button::Right), [WM_CONTEXTMENU]);
        assert_eq!(key_events(0, Button::Left), [WM_LBUTTONDOWN, WM_LBUTTONUP]);
        assert_eq!(key_events(3, Button::Right), [WM_RBUTTONDOWN, WM_RBUTTONUP]);
    }

    /// `guid` icon of `hwnd`, as a call from a window of process `pid` (the table is told the process by the caller).
    fn guid_call(message: u32, hwnd: isize, f: impl FnOnce(&mut Spec)) -> Packet {
        packet(message, |s| {
            s.flags = NIF_GUID | NIF_ICON | NIF_MESSAGE;
            s.guid = [9; 16];
            s.hwnd = hwnd;
            f(s);
        })
    }

    #[test]
    fn a_guid_of_another_apps_icon_cannot_change_delete_or_version_it_while_the_owner_lives() {
        let mut t = IconTable::default();
        let (owner, spoofer) = (100u32, 200u32);
        let alive = |_: u32| true;
        assert_eq!(
            t.apply_from(&guid_call(NIM_ADD, 0x10, |_| {}), owner, &alive),
            Outcome::Added
        );
        let key = key_of(&guid_call(NIM_ADD, 0x10, |_| {}).nid);

        // The spoofer's own window (another hwnd, another process) names the owner's GUID.
        let modify = guid_call(NIM_MODIFY, 0x20, |s| {
            s.flags |= NIF_TIP;
            s.tip = "pwned".into();
        });
        assert_eq!(t.apply_from(&modify, spoofer, &alive), Outcome::Refused);
        assert_eq!(
            t.apply_from(
                &guid_call(NIM_SETVERSION, 0x20, |s| s.version_or_timeout = 4),
                spoofer,
                &alive
            ),
            Outcome::Refused
        );
        assert_eq!(
            t.apply_from(&guid_call(NIM_DELETE, 0x20, |_| {}), spoofer, &alive),
            Outcome::Refused
        );
        let icon = t.get(&key).unwrap();
        assert_eq!(
            (icon.hwnd, icon.owner_pid, icon.version, icon.tip.as_str()),
            (0x10, owner, 0, "")
        );
        // An add of the same GUID is a duplicate, as before.
        assert_eq!(
            t.apply_from(&guid_call(NIM_ADD, 0x20, |_| {}), spoofer, &alive),
            Outcome::DuplicateAdd
        );

        // The owner itself (and its other windows) still can.
        assert_eq!(
            t.apply_from(
                &guid_call(NIM_SETVERSION, 0x10, |s| s.version_or_timeout = 4),
                owner,
                &alive
            ),
            Outcome::VersionSet(4)
        );
        assert_eq!(
            t.apply_from(&guid_call(NIM_MODIFY, 0x11, |_| {}), owner, &alive),
            Outcome::Modified
        );
        assert_eq!(
            t.get(&key).unwrap().hwnd,
            0x11,
            "the owner moved the icon to another of its windows"
        );
        assert_eq!(
            t.apply_from(&guid_call(NIM_DELETE, 0x11, |_| {}), owner, &alive),
            Outcome::Deleted
        );
    }

    #[test]
    fn a_call_whose_process_is_unknown_is_not_counted_as_another_apps() {
        // A GUID call with a null or dead `hWnd` has no process to name: the key is a guard against two apps picking the same
        // GUID, not against spoofing, so the call is the owner's as far as we can tell and the owner is not even asked.
        let mut t = IconTable::default();
        let key = key_of(&guid_call(NIM_ADD, 0x10, |_| {}).nid);
        assert_eq!(
            t.apply_from(&guid_call(NIM_ADD, 0x10, |_| {}), 100, &|_| true),
            Outcome::Added
        );
        let modify = guid_call(NIM_MODIFY, 0, |s| {
            s.flags |= NIF_TIP;
            s.tip = "from nowhere".into();
        });
        assert_eq!(
            t.apply_from(&modify, 0, &|_| panic!("an unknown caller asks nothing")),
            Outcome::Modified
        );
        let icon = t.get(&key).unwrap();
        assert_eq!(
            (icon.owner_pid, icon.hwnd, icon.tip.as_str()),
            (100, 0x10, "from nowhere"),
            "the owner and its window are kept"
        );
        assert_eq!(
            t.apply_from(
                &guid_call(NIM_SETVERSION, 0, |s| s.version_or_timeout = 4),
                0,
                &|_| true
            ),
            Outcome::VersionSet(4)
        );
        assert_eq!(
            t.apply_from(&guid_call(NIM_DELETE, 0, |_| {}), 0, &|_| true),
            Outcome::Deleted
        );
        // A known other process is still refused.
        t.apply_from(&guid_call(NIM_ADD, 0x10, |_| {}), 100, &|_| true);
        assert_eq!(
            t.apply_from(&guid_call(NIM_DELETE, 0x20, |_| {}), 200, &|_| true),
            Outcome::Refused
        );
    }

    #[test]
    fn the_owner_is_only_asked_when_another_process_calls() {
        let mut t = IconTable::default();
        t.apply_from(&guid_call(NIM_ADD, 0x10, |_| {}), 100, &|_| true);
        let asked = std::cell::Cell::new(0);
        let counting = |_: u32| {
            asked.set(asked.get() + 1);
            true
        };
        t.apply_from(&guid_call(NIM_MODIFY, 0x10, |_| {}), 100, &counting);
        t.apply_from(&guid_call(NIM_DELETE, 0x10, |_| {}), 100, &counting);
        assert_eq!(
            asked.get(),
            0,
            "the owner's own calls cost no process query"
        );
        // An owner we never knew (0) does not make a call foreign, and `apply` checks nothing.
        let mut u = IconTable::default();
        u.apply(&guid_call(NIM_ADD, 0x10, |_| {}));
        assert_eq!(
            u.apply_from(&guid_call(NIM_MODIFY, 0x20, |_| {}), 300, &|_| panic!(
                "no owner to ask"
            )),
            Outcome::Modified
        );
        assert_eq!(
            u.apply(&guid_call(NIM_DELETE, 0x20, |_| {})),
            Outcome::Deleted,
            "the window the icon moved to"
        );
    }

    #[test]
    fn an_owner_that_is_gone_gives_its_icon_up() {
        let mut t = IconTable::default();
        assert_eq!(
            t.apply_from(&guid_call(NIM_ADD, 0x10, |_| {}), 100, &|_| true),
            Outcome::Added
        );
        t.apply_from(&packet(NIM_ADD, |s| s.uid = 5), 100, &|_| true);
        let dead = |pid: u32| pid != 100;
        let key = key_of(&guid_call(NIM_ADD, 0x10, |_| {}).nid);
        let first_seq = t.get(&key).unwrap().seq;

        // The app started again (another process, the same GUID): its add replaces the dead one's entry, at the end.
        assert_eq!(
            t.apply_from(&guid_call(NIM_ADD, 0x40, |_| {}), 300, &dead),
            Outcome::Added
        );
        let icon = t.get(&key).unwrap();
        assert_eq!((icon.hwnd, icon.owner_pid, icon.version), (0x40, 300, 0));
        assert!(icon.seq > first_seq);
        assert_eq!(t.len(), 2, "replaced, not duplicated");
        assert!(
            t.owned_by(300) && t.owned_by(100),
            "the other icon of the dead process is still its own until the process end is seen"
        );

        // A modify from another process takes a dead owner's icon over.
        let mut u = IconTable::default();
        u.apply_from(&guid_call(NIM_ADD, 0x10, |_| {}), 100, &|_| true);
        assert_eq!(
            u.apply_from(&guid_call(NIM_MODIFY, 0x50, |_| {}), 400, &dead),
            Outcome::Modified
        );
        let taken = u.get(&key).unwrap();
        assert_eq!((taken.hwnd, taken.owner_pid), (0x50, 400));
        assert!(!u.owned_by(100));
    }

    #[test]
    fn every_event_a_click_or_a_hover_posts_has_a_name_for_the_log() {
        for e in [
            WM_MOUSEMOVE,
            WM_LBUTTONDOWN,
            WM_LBUTTONUP,
            WM_LBUTTONDBLCLK,
            WM_RBUTTONDOWN,
            WM_RBUTTONUP,
            WM_CONTEXTMENU,
            NIN_SELECT,
            NIN_KEYSELECT,
            NIN_POPUPOPEN,
            NIN_POPUPCLOSE,
        ] {
            assert_ne!(event_name(e), "?", "{e:#x}");
        }
        assert_eq!(event_name(WM_CONTEXTMENU), "WM_CONTEXTMENU");
        assert_eq!(event_name(0x1234), "?");
    }

    #[test]
    fn popup_events_only_for_version_4_icons_that_draw_their_own_tip() {
        assert!(wants_popup_events(4, false));
        assert!(
            !wants_popup_events(4, true),
            "the standard tooltip was asked for"
        );
        assert!(!wants_popup_events(3, false) && !wants_popup_events(0, false));
    }

    #[test]
    fn callback_versions_0_to_3() {
        for v in [0, 3] {
            assert_eq!(
                callback_params(v, WM_LBUTTONUP, 7, 100, 200),
                (7, WM_LBUTTONUP as isize)
            );
        }
        assert_eq!(
            callback_params(3, NIN_SELECT, 70000, 0, 0),
            (70000, NIN_SELECT as isize)
        );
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
