//! What the tray host knows, as pure data (no window, no handle is touched): the icon table of `dbb_win::tray`, the picture
//! of each icon, which process each icon's window belongs to, and the list the popover shows.
//!
//! The host's thread writes it (one `NIM_*` call at a time, under the lock of `tray`), the UI thread reads copies
//! ([`Model::views`]). A change is reported as "the visible list is not what it was", so the UI is woken only for what it
//! can show.

use std::collections::HashMap;
use std::sync::Arc;

use dbb_win::tray::{
    payload::{Packet, NIF_ICON},
    table::{Icon, IconKey, IconTable, Outcome},
};

/// Icons larger than this (a side, in pixels) are refused: a hostile app could send huge bitmaps without end.
pub const MAX_IMAGE_SIDE: u32 = 256;

/// An icon's picture: straight-alpha RGBA, `w * h * 4` bytes.
#[derive(Debug, PartialEq, Eq)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
    /// FNV-1a of the pixels and the size: equal pictures share one `Arc` (the cache in `host`), and the popover uploads a
    /// picture again only when this changed.
    pub hash: u64,
}

impl Image {
    pub fn new(w: u32, h: u32, rgba: Vec<u8>) -> Self {
        let hash = fnv(&rgba) ^ (u64::from(w) << 40) ^ (u64::from(h) << 20);
        Self { w, h, rgba, hash }
    }
}

/// FNV-1a over bytes.
pub fn fnv(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, x| {
        (h ^ u64::from(*x)).wrapping_mul(0x100_0000_01b3)
    })
}

/// One visible tray icon as the popover needs it. A copy: the model keeps changing on another thread.
#[derive(Clone, Debug)]
pub struct IconView {
    pub key: IconKey,
    pub hwnd: isize,
    pub uid: u32,
    /// The callback encoding: 0 until the app set a version (`NIM_SETVERSION`), then 3 or 4.
    pub version: u32,
    pub callback_msg: u32,
    pub tip: String,
    /// The app asked for the standard tooltip (`NIF_SHOWTIP`).
    pub show_tip: bool,
    pub image: Option<Arc<Image>>,
    /// The process that owns the icon (0: unknown), for `AllowSetForegroundWindow`.
    pub pid: u32,
}

impl PartialEq for IconView {
    fn eq(&self, o: &Self) -> bool {
        self.key == o.key
            && self.hwnd == o.hwnd
            && self.uid == o.uid
            && self.version == o.version
            && self.callback_msg == o.callback_msg
            && self.tip == o.tip
            && self.show_tip == o.show_tip
            && self.pid == o.pid
            && self.image.as_ref().map(|i| i.hash) == o.image.as_ref().map(|i| i.hash)
    }
}

impl Eq for IconView {}

/// What one `NIM_*` call did to the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Applied {
    pub outcome: Outcome,
    /// The list of visible icons is not the one before the call (an icon came, went, was hidden or shown, or its picture,
    /// tip or encoding changed).
    pub changed: bool,
    /// A process that owned an icon before the call and owns none now (its last icon was deleted, replaced or taken over):
    /// the wait on it is not needed any more.
    pub idle_pid: Option<u32>,
}

/// The `uID` of explorer's own volume icon, as observed live (2026-12-06): `pid=explorer hwnd=0x50408 id=100
/// tip="Speakers (USB): 100%"`. It is an observation, not documented: explorer's other icons (microphone, Bluetooth, Safely
/// Remove Hardware) have other ids and stay.
pub const EXPLORER_VOLUME_UID: u32 = 100;

/// The prefix of the class name of the ATL windows explorer's system icons call back to (the rest is an address that
/// changes every start): `hwnd=0x50408 class=ATL:00007FF90151A050`, observed live 2026-12-06. An observation, not documented.
pub const EXPLORER_ICON_CLASS_PREFIX: &str = "ATL:";

/// Whether `class` is the class of an explorer system-icon window ([`EXPLORER_ICON_CLASS_PREFIX`]).
pub fn is_explorer_icon_class(class: &str) -> bool {
    class.starts_with(EXPLORER_ICON_CLASS_PREFIX)
}

/// Whether an icon is explorer's own volume icon: owned by the shell's process (`explorer_pid`, 0: unknown, nothing is
/// hidden) with the id above, and (`shell_window`) calling back to one of explorer's system-icon windows. Two signals: the
/// id alone would also match an icon of explorer's that merely shares it. Our own speaker item is the volume control, so
/// this one would be a duplicate (owner decision 2026-12-06: hide only the volume).
pub fn is_explorer_volume(owner_pid: u32, explorer_pid: u32, uid: u32, shell_window: bool) -> bool {
    explorer_pid != 0 && owner_pid == explorer_pid && uid == EXPLORER_VOLUME_UID && shell_window
}

#[derive(Default)]
pub struct Model {
    table: IconTable,
    images: HashMap<IconKey, Arc<Image>>,
    /// The process of the shell window (explorer), for [`is_explorer_volume`]; the UI sets it before it reads (0: unknown).
    explorer_pid: u32,
    /// Whether an icon's window is one of explorer's system-icon windows (a class check of the host); `None`: every window is
    /// (the model alone touches no handle).
    shell_window: Option<fn(isize) -> bool>,
    /// The hidden volume icons already logged (one info line each).
    announced: std::sync::Mutex<std::collections::HashSet<IconKey>>,
}

impl Model {
    /// Names the shell's process, whose volume icon is not listed ([`is_explorer_volume`]).
    pub fn set_explorer_pid(&mut self, pid: u32) {
        self.explorer_pid = pid;
    }

    /// Sets the check of a window's class for [`is_explorer_volume`].
    pub fn set_shell_window_check(&mut self, check: fn(isize) -> bool) {
        self.shell_window = Some(check);
    }

    /// Whether the list leaves `i` out: explorer's volume icon, logged once with its tip when it is first left out.
    fn hides(&self, i: &Icon) -> bool {
        // The class is asked only of an icon that passed the cheap tests: one icon at most, never a window per icon.
        let cheap = is_explorer_volume(i.owner_pid, self.explorer_pid, i.uid, true);
        let hidden = cheap && self.shell_window.is_none_or(|check| check(i.hwnd));
        if hidden {
            let first = self
                .announced
                .lock()
                .map(|mut a| a.insert(i.key.clone()))
                .unwrap_or(false);
            if first {
                log::info!("tray: explorer's volume icon is left out of the bar (pid {} uid {} tip {:?}); the speaker item is the control", i.owner_pid, i.uid, i.tip);
            }
        }
        hidden
    }

    /// Applies one parsed call. `image`: the picture extracted from `p`'s `hIcon` (only given when the call carries
    /// `NIF_ICON`); `pid`: the process of the call's window (0: unknown); `alive`: whether a process still runs (asked only
    /// when another process than an icon's owner calls, see `IconTable::apply_from`).
    pub fn apply(
        &mut self,
        p: &Packet,
        image: Option<Arc<Image>>,
        pid: u32,
        alive: &dyn Fn(u32) -> bool,
    ) -> Applied {
        let before = self.views();
        let key = dbb_win::tray::table::key_of(&p.nid);
        let owner_before = self
            .table
            .get(&key)
            .map(|i| i.owner_pid)
            .filter(|o| *o != 0);
        let outcome = self.table.apply_from(p, pid, alive);
        match outcome {
            Outcome::Added | Outcome::Modified => {
                // A replaced icon (its owner was gone) starts without the old picture.
                if outcome == Outcome::Added {
                    self.images.remove(&key);
                }
                if p.nid.flags & NIF_ICON != 0 {
                    match image {
                        Some(img) => {
                            self.images.insert(key, img);
                        }
                        // An icon the app took away (`hIcon` 0) or one that could not be read: no picture, not a stale one.
                        None => {
                            self.images.remove(&key);
                        }
                    }
                }
            }
            Outcome::Deleted => {
                self.images.remove(&key);
            }
            _ => {}
        }
        let idle_pid = match outcome {
            Outcome::Added | Outcome::Modified | Outcome::Deleted => {
                owner_before.filter(|o| !self.table.owned_by(*o))
            }
            _ => None,
        };
        Applied {
            outcome,
            changed: self.views() != before,
            idle_pid,
        }
    }

    /// The visible icons in the order apps added them.
    pub fn views(&self) -> Vec<IconView> {
        self.table
            .visible()
            .into_iter()
            .filter(|i| !self.hides(i))
            .map(|i| IconView {
                key: i.key.clone(),
                hwnd: i.hwnd,
                uid: i.uid,
                version: i.version,
                callback_msg: i.callback_msg,
                tip: i.tip.clone(),
                show_tip: i.show_tip,
                image: self.images.get(&i.key).cloned(),
                pid: i.owner_pid,
            })
            .collect()
    }

    /// How many icons are visible and have a window (`alive`), with nothing removed.
    #[cfg(test)]
    pub fn visible_count(&self, alive: impl Fn(isize) -> bool) -> usize {
        self.table
            .visible()
            .into_iter()
            .filter(|i| alive(i.hwnd) && !self.hides(i))
            .count()
    }

    /// Every icon, hidden ones too.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.table.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.table.is_empty()
    }

    /// Removes the icons whose window `alive` says is gone (an app that ended without `NIM_DELETE`). `true` when the visible
    /// list changed.
    pub fn prune(&mut self, alive: impl Fn(isize) -> bool) -> bool {
        let before = self.views();
        self.table.retain(|i| alive(i.hwnd));
        self.after_removal();
        self.views() != before
    }

    /// Removes the icons of windows of process `pid` (the process ended). `true` when the visible list changed.
    pub fn remove_pid(&mut self, pid: u32) -> bool {
        let before = self.views();
        self.table.retain(|i| i.owner_pid != pid);
        self.after_removal();
        self.views() != before
    }

    /// Whether process `pid` owns an icon.
    #[cfg(test)]
    pub fn owns(&self, pid: u32) -> bool {
        self.table.owned_by(pid)
    }

    /// Forgets everything (the host stops: apps add their icons to explorer again).
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The distinct processes of the icons.
    #[cfg(test)]
    pub fn pids(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self
            .table
            .sorted()
            .iter()
            .map(|i| i.owner_pid)
            .filter(|p| *p != 0)
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    fn after_removal(&mut self) {
        let table = &self.table;
        self.images.retain(|k, _| table.get(k).is_some());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dbb_win::tray::payload::{
        parse,
        synth::{build, Spec},
        NIF_GUID, NIF_ICON, NIF_MESSAGE, NIF_STATE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
        NIM_SETVERSION,
    };
    use dbb_win::tray::table::NIS_HIDDEN;

    fn packet(message: u32, f: impl FnOnce(&mut Spec)) -> Packet {
        let mut s = Spec {
            message,
            ..Spec::default()
        };
        f(&mut s);
        parse(&build(&s)).unwrap()
    }

    fn img(v: u8) -> Arc<Image> {
        Arc::new(Image::new(1, 1, vec![v, v, v, 255]))
    }

    impl Model {
        /// `apply` with every process alive.
        fn put(&mut self, p: &Packet, image: Option<Arc<Image>>, pid: u32) -> Applied {
            self.apply(p, image, pid, &|_| true)
        }
    }

    fn guid_packet(message: u32, hwnd: isize, f: impl FnOnce(&mut Spec)) -> Packet {
        packet(message, |s| {
            s.flags = NIF_GUID | NIF_ICON | NIF_MESSAGE | NIF_TIP;
            s.guid = [5; 16];
            s.hwnd = hwnd;
            f(s);
        })
    }

    #[test]
    fn another_apps_guid_changes_nothing_while_the_owner_lives_and_a_restart_replaces_a_dead_owners_icon(
    ) {
        let mut m = Model::default();
        m.put(
            &guid_packet(NIM_ADD, 0x10, |s| s.tip = "mine".into()),
            Some(img(1)),
            100,
        );
        // A process with its own window names the GUID: refused, nothing visible changes.
        let spoof = m.put(
            &guid_packet(NIM_MODIFY, 0x20, |s| s.tip = "pwned".into()),
            Some(img(9)),
            200,
        );
        assert_eq!(
            (spoof.outcome, spoof.changed, spoof.idle_pid),
            (Outcome::Refused, false, None)
        );
        let del = m.put(&guid_packet(NIM_DELETE, 0x20, |_| {}), None, 200);
        assert_eq!((del.outcome, del.changed), (Outcome::Refused, false));
        let v = m.views();
        assert_eq!(
            (
                v[0].tip.as_str(),
                v[0].pid,
                v[0].hwnd,
                v[0].image.as_ref().unwrap().rgba[0]
            ),
            ("mine", 100, 0x10, 1)
        );

        // The owner is gone: the app started again under the same GUID and its add replaces the entry (and the picture).
        let dead = |pid: u32| pid != 100;
        let again = m.apply(
            &guid_packet(NIM_ADD, 0x30, |s| s.tip = "again".into()),
            Some(img(2)),
            300,
            &dead,
        );
        assert_eq!(
            (again.outcome, again.changed, again.idle_pid),
            (Outcome::Added, true, Some(100))
        );
        let v = m.views();
        assert_eq!(v.len(), 1);
        assert_eq!(
            (
                v[0].tip.as_str(),
                v[0].pid,
                v[0].hwnd,
                v[0].image.as_ref().unwrap().rgba[0]
            ),
            ("again", 300, 0x30, 2)
        );
        assert_eq!(m.pids(), [300], "the dead process is not listed any more");
        assert!(!m.owns(100) && m.owns(300));
    }

    #[test]
    fn only_explorers_own_volume_icon_is_left_out_of_the_list_and_the_count() {
        // The rule: the shell's process and the id seen live; no known shell process hides nothing.
        assert!(is_explorer_volume(900, 900, 100, true));
        assert!(
            !is_explorer_volume(900, 900, 101, true),
            "explorer's microphone, Bluetooth, Safely Remove keep other ids"
        );
        assert!(
            !is_explorer_volume(901, 900, 100, true),
            "another program's icon with the same id is not explorer's"
        );
        assert!(
            !is_explorer_volume(0, 0, 100, true) && !is_explorer_volume(900, 0, 100, true),
            "an unknown shell process hides nothing"
        );
        assert!(
            !is_explorer_volume(900, 900, 100, false),
            "an icon of explorer's with that id but another kind of window stays"
        );
        assert!(
            is_explorer_icon_class("ATL:00007FF90151A050")
                && !is_explorer_icon_class("Shell_TrayWnd")
        );

        let mut m = Model::default();
        m.set_explorer_pid(900);
        m.put(&packet(NIM_ADD, |s| s.uid = 100), Some(img(1)), 900); // the volume icon
        m.put(&packet(NIM_ADD, |s| s.uid = 101), Some(img(2)), 900); // another explorer icon
        m.put(
            &packet(NIM_ADD, |s| {
                s.uid = 100;
                s.hwnd = 0x99;
            }),
            Some(img(3)),
            777,
        ); // an app's id 100, a window of its own
        let uids: Vec<(u32, u32)> = m.views().iter().map(|v| (v.pid, v.uid)).collect();
        assert_eq!(
            uids,
            [(900, 101), (777, 100)],
            "the volume icon is not listed"
        );
        assert_eq!(
            m.visible_count(|_| true),
            2,
            "the chevron's count and the list agree"
        );
        assert_eq!(
            m.len(),
            3,
            "the host still holds all of them: only the list leaves it out"
        );
    }

    #[test]
    fn the_class_of_the_icons_window_is_the_second_signal_and_a_left_out_icon_reports_no_change() {
        let mut m = Model::default();
        m.set_explorer_pid(900);
        // Window 0x10 is one of explorer's system-icon windows, 0x20 another kind.
        m.set_shell_window_check(|h| h == 0x10);
        let volume = |hwnd: isize| {
            packet(NIM_ADD, move |s| {
                s.uid = 100;
                s.hwnd = hwnd;
            })
        };
        let a = m.put(&volume(0x10), Some(img(1)), 900);
        assert!(!a.changed, "a left-out icon wakes nobody");
        assert!(m.views().is_empty());
        m.put(&volume(0x20), Some(img(2)), 900);
        assert_eq!(
            m.views().len(),
            1,
            "the id alone is not enough: another window's icon stays"
        );
        // An app that refreshes the left-out icon (the volume changes) changes nothing the UI could show.
        let again = m.put(
            &packet(NIM_MODIFY, |s| {
                s.uid = 100;
                s.hwnd = 0x10;
                s.flags = NIF_TIP;
                s.tip = "Speakers: 40%".into();
            }),
            None,
            900,
        );
        assert!(!again.changed);
    }

    #[test]
    fn the_last_icon_of_a_process_that_goes_makes_it_idle() {
        let mut m = Model::default();
        m.put(&packet(NIM_ADD, |s| s.uid = 1), None, 500);
        m.put(&packet(NIM_ADD, |s| s.uid = 2), None, 500);
        let first = m.put(&packet(NIM_DELETE, |s| s.uid = 1), None, 500);
        assert_eq!(
            (first.outcome, first.idle_pid),
            (Outcome::Deleted, None),
            "it still owns another icon"
        );
        let last = m.put(&packet(NIM_DELETE, |s| s.uid = 2), None, 500);
        assert_eq!(last.idle_pid, Some(500), "no wait on it is needed any more");
    }

    #[test]
    fn the_icon_count_skips_icons_whose_window_is_gone_without_removing_them() {
        let mut m = Model::default();
        for (hwnd, uid) in [(10isize, 1u32), (20, 1)] {
            m.put(
                &packet(NIM_ADD, |s| {
                    s.hwnd = hwnd;
                    s.uid = uid;
                }),
                None,
                1,
            );
        }
        assert_eq!(m.visible_count(|_| true), 2);
        assert_eq!(m.visible_count(|h| h != 10), 1);
        assert_eq!(
            m.len(),
            2,
            "counting removes nothing; the next `prune` does"
        );
    }

    #[test]
    fn an_added_icon_is_visible_with_its_picture_and_its_process() {
        let mut m = Model::default();
        let a = m.put(&packet(NIM_ADD, |_| {}), Some(img(1)), 4242);
        assert_eq!((a.outcome, a.changed), (Outcome::Added, true));
        let v = m.views();
        assert_eq!(v.len(), 1);
        assert_eq!(
            (v[0].uid, v[0].tip.as_str(), v[0].pid, v[0].version),
            (7, "Example tray icon", 4242, 0)
        );
        assert_eq!(
            v[0].image.as_ref().map(|i| i.rgba.clone()),
            Some(vec![1, 1, 1, 255])
        );
        assert_eq!(m.visible_count(|_| true), 1);
    }

    #[test]
    fn a_modify_that_changes_nothing_visible_reports_no_change() {
        let mut m = Model::default();
        m.put(&packet(NIM_ADD, |_| {}), Some(img(1)), 1);
        // The same tip and the same picture again (an app that refreshes every second).
        let same = m.put(
            &packet(NIM_MODIFY, |s| s.flags = NIF_ICON | NIF_TIP),
            Some(img(1)),
            1,
        );
        assert_eq!((same.outcome, same.changed), (Outcome::Modified, false));
        let tip = m.put(
            &packet(NIM_MODIFY, |s| {
                s.flags = NIF_TIP;
                s.tip = "other".into();
            }),
            None,
            1,
        );
        assert!(tip.changed);
        let pic = m.put(&packet(NIM_MODIFY, |s| s.flags = NIF_ICON), Some(img(9)), 1);
        assert!(pic.changed);
        assert_eq!(m.views()[0].image.as_ref().unwrap().rgba[0], 9);
    }

    #[test]
    fn a_modify_without_the_icon_flag_keeps_the_picture_and_one_with_it_but_no_picture_drops_it() {
        let mut m = Model::default();
        m.put(&packet(NIM_ADD, |_| {}), Some(img(1)), 1);
        m.put(
            &packet(NIM_MODIFY, |s| {
                s.flags = NIF_TIP;
                s.tip = "x".into();
            }),
            None,
            1,
        );
        assert!(
            m.views()[0].image.is_some(),
            "NIF_TIP alone leaves the picture"
        );
        m.put(&packet(NIM_MODIFY, |s| s.flags = NIF_ICON), None, 1);
        assert!(
            m.views()[0].image.is_none(),
            "the icon was taken away or could not be read"
        );
    }

    #[test]
    fn a_hidden_icon_is_not_listed_and_comes_back_when_shown() {
        let mut m = Model::default();
        m.put(
            &packet(NIM_ADD, |s| {
                s.flags = NIF_MESSAGE | NIF_STATE;
                s.state = NIS_HIDDEN;
                s.state_mask = NIS_HIDDEN;
            }),
            None,
            1,
        );
        assert_eq!(
            (m.visible_count(|_| true), m.len()),
            (0, 1),
            "known, not shown"
        );
        let shown = m.put(
            &packet(NIM_MODIFY, |s| {
                s.flags = NIF_STATE;
                s.state = 0;
                s.state_mask = NIS_HIDDEN;
            }),
            None,
            1,
        );
        assert!(shown.changed && m.visible_count(|_| true) == 1);
    }

    #[test]
    fn the_version_decides_the_encoding_and_a_delete_forgets_everything_of_the_icon() {
        let mut m = Model::default();
        m.put(&packet(NIM_ADD, |_| {}), Some(img(1)), 77);
        let v = m.put(
            &packet(NIM_SETVERSION, |s| s.version_or_timeout = 4),
            None,
            0,
        );
        assert!(
            v.changed,
            "the callback encoding is part of what the popover uses"
        );
        assert_eq!(m.views()[0].version, 4);
        let d = m.put(&packet(NIM_DELETE, |_| {}), None, 0);
        assert_eq!((d.outcome, d.changed), (Outcome::Deleted, true));
        assert!(m.views().is_empty() && m.is_empty() && m.pids().is_empty());
        assert!(m.images.is_empty());
    }

    #[test]
    fn icons_of_a_window_that_is_gone_are_removed_and_the_others_stay() {
        let mut m = Model::default();
        for (hwnd, uid) in [(10isize, 1u32), (10, 2), (20, 1)] {
            m.put(
                &packet(NIM_ADD, |s| {
                    s.hwnd = hwnd;
                    s.uid = uid;
                }),
                Some(img(uid as u8)),
                hwnd as u32,
            );
        }
        assert!(!m.prune(|_| true), "everything alive: nothing changed");
        assert!(m.prune(|h| h != 10));
        assert_eq!(
            m.views()
                .iter()
                .map(|v| (v.hwnd, v.uid))
                .collect::<Vec<_>>(),
            [(20, 1)]
        );
        assert_eq!(
            (m.images.len(), m.pids()),
            (1, vec![20]),
            "pictures and processes of the removed ones go too"
        );
    }

    #[test]
    fn a_process_that_ended_takes_its_icons_with_it() {
        let mut m = Model::default();
        m.put(&packet(NIM_ADD, |s| s.hwnd = 10), Some(img(1)), 500);
        m.put(&packet(NIM_ADD, |s| s.hwnd = 20), Some(img(2)), 600);
        m.put(
            &packet(NIM_ADD, |s| {
                s.hwnd = 30;
                s.uid = 9;
            }),
            Some(img(3)),
            500,
        );
        assert_eq!(m.pids(), [500, 600]);
        assert!(m.remove_pid(500));
        assert_eq!(m.views().iter().map(|v| v.hwnd).collect::<Vec<_>>(), [20]);
        assert!(!m.remove_pid(500), "nothing left of it");
        m.clear();
        assert!(m.is_empty() && m.views().is_empty());
    }

    #[test]
    fn equal_views_compare_pictures_by_hash() {
        let mut m = Model::default();
        m.put(&packet(NIM_ADD, |_| {}), Some(img(1)), 1);
        let a = m.views();
        let b = m.views();
        assert_eq!(a, b);
        let mut c = b.clone();
        c[0].image = Some(Arc::new(Image::new(1, 1, vec![2, 2, 2, 255])));
        assert_ne!(a, c);
        assert_ne!(
            Image::new(1, 2, vec![0; 8]).hash,
            Image::new(2, 1, vec![0; 8]).hash,
            "the size is part of the hash"
        );
    }
}
