//! The icon table the host keeps (what `Shell_NotifyIcon` calls mean) and the documented `uCallbackMessage` encoding.
//! Pure: packets in, state and outcomes out.

use super::payload::{
    Nid, Packet, NIF_GUID, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_STATE, NIF_TIP, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NIM_SETFOCUS, NIM_SETVERSION,
};
use std::collections::{HashMap, VecDeque};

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
    /// `NIM_ADD` of an icon that exists, from a window of another process than its (living) owner: explorer refuses it too.
    /// The owner's own repeated `NIM_ADD` is [`Outcome::Modified`].
    DuplicateAdd,
    /// `NIM_MODIFY` (that is not [`Outcome::Adoptable`]), `NIM_DELETE`, `NIM_SETFOCUS` or `NIM_SETVERSION` of an icon we do
    /// not know (explorer may).
    UnknownIcon,
    /// `NIM_MODIFY` of an icon we do not know that carries enough to show and call back ([`adoptable`]) and was not deleted
    /// lately. Nothing changed: the icon may be one whose add went to explorer, or one the app just deleted. The host adopts
    /// it ([`IconTable::adopt`], outcome [`Outcome::Added`]) only when explorer, which got the same call, answers `TRUE`
    /// (it holds the icon).
    Adoptable,
    /// `NIM_SETVERSION` with a version other than 0, 3, 4.
    BadVersion(u32),
    TableFull,
    /// `NIM_MODIFY`, `NIM_DELETE` or `NIM_SETVERSION` of an icon that belongs to a process that lives, from a window of another
    /// process (a GUID taken from another app's icon): nothing changed.
    Refused,
}

/// `NIM_SETVERSION` calls for icons we did not know yet that are remembered (version, caller's process) until the icon
/// arrives by an adopted `NIM_MODIFY`. Bounded: hostile senders cannot grow it (the oldest is dropped past this).
const MAX_PENDING_VERSIONS: usize = 64;

/// Keys of icons deleted lately (by the app's own `NIM_DELETE`) that a late `NIM_MODIFY` must not bring back. Bounded, the
/// oldest dropped first.
const MAX_DELETED: usize = 32;

#[derive(Default)]
pub struct IconTable {
    icons: HashMap<IconKey, Icon>,
    next_seq: u64,
    /// `(key, version, caller's process)`, oldest first.
    pending_versions: VecDeque<(IconKey, u32, u32)>,
    /// Keys deleted lately, oldest first (see [`MAX_DELETED`]).
    deleted: VecDeque<IconKey>,
}

/// Whether a `NIM_MODIFY` of an icon we do not hold carries enough to show it and call back: a window, a callback message
/// and a picture, from a window whose process is known (`caller`). An app whose `NIM_ADD` went to explorer's hidden tray
/// (our window was not first at that moment) keeps updating its icon; once explorer says it holds it, the update brings it
/// to us ([`IconTable::adopt`]).
pub fn adoptable(nid: &Nid, caller: u32) -> bool {
    caller != 0
        && nid.hwnd != 0
        && nid.flags & NIF_MESSAGE != 0
        && nid.callback_msg != 0
        && nid.flags & NIF_ICON != 0
        && nid.hicon != 0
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
    /// The key of the icon a call names. A call of an icon that was added with a GUID may name it by window and id only (a
    /// `NIM_SETVERSION` or `NIM_MODIFY` without `NIF_GUID`): when no icon has the call's own key, the icon with the same
    /// window and id is the one meant. A call that carries a GUID names that GUID alone, and a call without a window has
    /// nothing to match.
    pub fn resolve(&self, nid: &Nid) -> IconKey {
        let key = key_of(nid);
        if matches!(key, IconKey::Guid(_)) || nid.hwnd == 0 || self.icons.contains_key(&key) {
            return key;
        }
        self.icons
            .values()
            .find(|i| i.hwnd == nid.hwnd && i.uid == nid.uid)
            .map_or(key, |i| i.key.clone())
    }

    /// The key a call acts on: its own for an add (a new icon), [`resolve`](Self::resolve) for every other call.
    pub fn key_for(&self, p: &Packet) -> IconKey {
        if p.message == NIM_ADD {
            key_of(&p.nid)
        } else {
            self.resolve(&p.nid)
        }
    }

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
        let key = self.key_for(p);
        match p.message {
            NIM_ADD => {
                if let Some(old) = self.icons.get_mut(&key) {
                    if old.owner_pid != 0 && caller != old.owner_pid && !alive(old.owner_pid) {
                        self.icons.remove(&key);
                    } else if foreign(old, &p.nid, caller, alive) {
                        return Outcome::DuplicateAdd;
                    } else {
                        // The owner added its icon again (an app that repeats the call until it is told it worked, or
                        // started again): the call carries the icon's new state, so it is applied like a modify.
                        merge(old, &p.nid, caller);
                        return Outcome::Modified;
                    }
                }
                // A new icon starts at version 0 (what an earlier `NIM_SETVERSION` said is not the new add's), and an
                // add is the app saying the icon exists: a delete before it no longer counts.
                self.forget_version(&key);
                self.deleted.retain(|k| *k != key);
                self.insert(key, &p.nid, caller, 0)
            }
            NIM_MODIFY => match self.icons.get_mut(&key) {
                Some(icon) if foreign(icon, &p.nid, caller, alive) => Outcome::Refused,
                Some(icon) => {
                    merge(icon, &p.nid, caller);
                    Outcome::Modified
                }
                None if adoptable(&p.nid, caller) && !self.deleted.contains(&key) => {
                    Outcome::Adoptable
                }
                None => Outcome::UnknownIcon,
            },
            NIM_DELETE => match self.icons.get(&key) {
                Some(icon) if foreign(icon, &p.nid, caller, alive) => Outcome::Refused,
                Some(icon) => {
                    // The key an update that names the icon by window and id only would have.
                    let by_id = IconKey::Id {
                        hwnd: icon.hwnd,
                        uid: icon.uid,
                    };
                    self.icons.remove(&key);
                    self.note_deleted(key);
                    self.note_deleted(by_id);
                    Outcome::Deleted
                }
                None => {
                    // Explorer may have held it: the app's own delete, so a late update must not bring it to us.
                    self.forget_version(&key);
                    self.note_deleted(key);
                    Outcome::UnknownIcon
                }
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
                    None => {
                        self.remember_version(key, v, caller);
                        Outcome::UnknownIcon
                    }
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

    /// Adopts the icon of a `NIM_MODIFY` that was [`Outcome::Adoptable`]: [`Outcome::Added`], at the version the same process
    /// set before, if any. The caller makes sure explorer holds the icon (its answer to the same call was `TRUE`): the table
    /// cannot know. Any other call, an icon that exists, or one deleted lately is [`Outcome::UnknownIcon`], nothing changes.
    pub fn adopt(&mut self, p: &Packet, caller: u32) -> Outcome {
        let key = self.key_for(p);
        if p.message != NIM_MODIFY
            || self.icons.contains_key(&key)
            || self.deleted.contains(&key)
            || !adoptable(&p.nid, caller)
        {
            return Outcome::UnknownIcon;
        }
        let version = self.take_version(&key, caller);
        self.insert(key, &p.nid, caller, version)
    }

    /// `NIM_SETVERSION` of an icon explorer holds: if its next `NIM_MODIFY` reaches us, the icon is adopted at this version.
    /// The oldest of [`MAX_PENDING_VERSIONS`] makes room.
    fn remember_version(&mut self, key: IconKey, version: u32, caller: u32) {
        if caller != 0 && matches!(version, NOTIFYICON_VERSION | NOTIFYICON_VERSION_4) {
            self.forget_version(&key);
            self.pending_versions.push_back((key, version, caller));
            while self.pending_versions.len() > MAX_PENDING_VERSIONS {
                self.pending_versions.pop_front();
            }
        }
    }

    fn forget_version(&mut self, key: &IconKey) {
        self.pending_versions.retain(|(k, ..)| k != key);
    }

    /// The version `caller` set for `key` before the icon arrived (0: none, or set by another process).
    fn take_version(&mut self, key: &IconKey, caller: u32) -> u32 {
        let at = self.pending_versions.iter().position(|(k, ..)| k == key);
        match at.and_then(|i| self.pending_versions.remove(i)) {
            Some((_, v, pid)) if pid == caller => v,
            _ => 0,
        }
    }

    /// Forgets the versions process `pid` set for icons we never got (it ended).
    pub fn forget_pid(&mut self, pid: u32) {
        self.pending_versions.retain(|(_, _, p)| *p != pid);
    }

    fn note_deleted(&mut self, key: IconKey) {
        self.deleted.retain(|k| *k != key);
        self.deleted.push_back(key);
        while self.deleted.len() > MAX_DELETED {
            self.deleted.pop_front();
        }
    }

    /// A new icon from a call (`NIM_ADD`, or a `NIM_MODIFY` taken as one) at `version`.
    fn insert(&mut self, key: IconKey, nid: &Nid, caller: u32, version: u32) -> Outcome {
        if self.icons.len() >= MAX_ICONS {
            return Outcome::TableFull;
        }
        self.next_seq += 1;
        let mut icon = Icon {
            key: key.clone(),
            hwnd: 0,
            uid: 0,
            version,
            callback_msg: 0,
            hicon: 0,
            tip: String::new(),
            state: 0,
            show_tip: false,
            seq: self.next_seq,
            owner_pid: 0,
        };
        merge(&mut icon, nid, caller);
        self.icons.insert(key, icon);
        Outcome::Added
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

    /// Icons by remembered rank (`rank`: the place of an icon in `tray::order`, `None` when it has none): ranked ones first in
    /// rank order, the others after them in the order apps added them.
    pub fn ordered_by(&self, rank: impl Fn(&Icon) -> Option<usize>) -> Vec<&Icon> {
        let mut v: Vec<&Icon> = self.icons.values().collect();
        v.sort_by_cached_key(|i| {
            let r = rank(i);
            (r.is_none(), r.unwrap_or(0), i.seq)
        });
        v
    }

    /// [`ordered_by`](Self::ordered_by) without `NIS_HIDDEN` icons.
    pub fn visible_by(&self, rank: impl Fn(&Icon) -> Option<usize>) -> Vec<&Icon> {
        let mut v = self.ordered_by(rank);
        v.retain(|i| !i.hidden());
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

mod restore;
pub use restore::restore_key;

#[cfg(test)]
mod tests;
