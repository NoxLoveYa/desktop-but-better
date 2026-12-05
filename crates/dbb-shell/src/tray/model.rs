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
    table::{IconKey, IconTable, Outcome},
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
    b.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, x| (h ^ u64::from(*x)).wrapping_mul(0x100_0000_01b3))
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
    /// The process of `hwnd` when the icon was added (0: unknown), for `AllowSetForegroundWindow`.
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

/// What one `NIM_*` call did to the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Applied {
    pub outcome: Outcome,
    /// The list of visible icons is not the one before the call (an icon came, went, was hidden or shown, or its picture,
    /// tip or encoding changed).
    pub changed: bool,
}

#[derive(Default)]
pub struct Model {
    table: IconTable,
    images: HashMap<IconKey, Arc<Image>>,
    /// The process each icon window belonged to when an icon of it was added.
    pids: HashMap<isize, u32>,
}

impl Model {
    /// Applies one parsed call. `image`: the picture extracted from `p`'s `hIcon` (only given when the call carries
    /// `NIF_ICON`); `pid`: the process of the call's window (0: unknown).
    pub fn apply(&mut self, p: &Packet, image: Option<Arc<Image>>, pid: u32) -> Applied {
        let before = self.views();
        let outcome = self.table.apply(p);
        let key = dbb_win::tray::table::key_of(&p.nid);
        match outcome {
            Outcome::Added | Outcome::Modified => {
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
                if outcome == Outcome::Added && pid != 0 {
                    self.pids.insert(p.nid.hwnd, pid);
                }
            }
            Outcome::Deleted => {
                self.images.remove(&key);
                self.forget_unused_windows();
            }
            _ => {}
        }
        Applied { outcome, changed: self.views() != before }
    }

    /// The visible icons in the order apps added them.
    pub fn views(&self) -> Vec<IconView> {
        self.table
            .visible()
            .into_iter()
            .map(|i| IconView {
                key: i.key.clone(),
                hwnd: i.hwnd,
                uid: i.uid,
                version: i.version,
                callback_msg: i.callback_msg,
                tip: i.tip.clone(),
                show_tip: i.show_tip,
                image: self.images.get(&i.key).cloned(),
                pid: self.pids.get(&i.hwnd).copied().unwrap_or(0),
            })
            .collect()
    }

    pub fn visible_count(&self) -> usize {
        self.table.visible().len()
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
        let pids = &self.pids;
        self.table.retain(|i| pids.get(&i.hwnd) != Some(&pid));
        self.after_removal();
        self.views() != before
    }

    /// Forgets everything (the host stops: apps add their icons to explorer again).
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The distinct processes of the icons.
    #[cfg(test)]
    pub fn pids(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.pids.values().copied().collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    fn after_removal(&mut self) {
        let table = &self.table;
        self.images.retain(|k, _| table.get(k).is_some());
        self.forget_unused_windows();
    }

    fn forget_unused_windows(&mut self) {
        let live = self.table.windows();
        self.pids.retain(|h, _| live.binary_search(h).is_ok());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dbb_win::tray::payload::{
        parse,
        synth::{build, Spec},
        NIF_ICON, NIF_MESSAGE, NIF_STATE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    };
    use dbb_win::tray::table::NIS_HIDDEN;

    fn packet(message: u32, f: impl FnOnce(&mut Spec)) -> Packet {
        let mut s = Spec { message, ..Spec::default() };
        f(&mut s);
        parse(&build(&s)).unwrap()
    }

    fn img(v: u8) -> Arc<Image> {
        Arc::new(Image::new(1, 1, vec![v, v, v, 255]))
    }

    #[test]
    fn an_added_icon_is_visible_with_its_picture_and_its_process() {
        let mut m = Model::default();
        let a = m.apply(&packet(NIM_ADD, |_| {}), Some(img(1)), 4242);
        assert_eq!((a.outcome, a.changed), (Outcome::Added, true));
        let v = m.views();
        assert_eq!(v.len(), 1);
        assert_eq!((v[0].uid, v[0].tip.as_str(), v[0].pid, v[0].version), (7, "Example tray icon", 4242, 0));
        assert_eq!(v[0].image.as_ref().map(|i| i.rgba.clone()), Some(vec![1, 1, 1, 255]));
        assert_eq!(m.visible_count(), 1);
    }

    #[test]
    fn a_modify_that_changes_nothing_visible_reports_no_change() {
        let mut m = Model::default();
        m.apply(&packet(NIM_ADD, |_| {}), Some(img(1)), 1);
        // The same tip and the same picture again (an app that refreshes every second).
        let same = m.apply(&packet(NIM_MODIFY, |s| s.flags = NIF_ICON | NIF_TIP), Some(img(1)), 1);
        assert_eq!((same.outcome, same.changed), (Outcome::Modified, false));
        let tip = m.apply(&packet(NIM_MODIFY, |s| {
            s.flags = NIF_TIP;
            s.tip = "other".into();
        }), None, 1);
        assert!(tip.changed);
        let pic = m.apply(&packet(NIM_MODIFY, |s| s.flags = NIF_ICON), Some(img(9)), 1);
        assert!(pic.changed);
        assert_eq!(m.views()[0].image.as_ref().unwrap().rgba[0], 9);
    }

    #[test]
    fn a_modify_without_the_icon_flag_keeps_the_picture_and_one_with_it_but_no_picture_drops_it() {
        let mut m = Model::default();
        m.apply(&packet(NIM_ADD, |_| {}), Some(img(1)), 1);
        m.apply(&packet(NIM_MODIFY, |s| {
            s.flags = NIF_TIP;
            s.tip = "x".into();
        }), None, 1);
        assert!(m.views()[0].image.is_some(), "NIF_TIP alone leaves the picture");
        m.apply(&packet(NIM_MODIFY, |s| s.flags = NIF_ICON), None, 1);
        assert!(m.views()[0].image.is_none(), "the icon was taken away or could not be read");
    }

    #[test]
    fn a_hidden_icon_is_not_listed_and_comes_back_when_shown() {
        let mut m = Model::default();
        m.apply(&packet(NIM_ADD, |s| {
            s.flags = NIF_MESSAGE | NIF_STATE;
            s.state = NIS_HIDDEN;
            s.state_mask = NIS_HIDDEN;
        }), None, 1);
        assert_eq!((m.visible_count(), m.len()), (0, 1), "known, not shown");
        let shown = m.apply(&packet(NIM_MODIFY, |s| {
            s.flags = NIF_STATE;
            s.state = 0;
            s.state_mask = NIS_HIDDEN;
        }), None, 1);
        assert!(shown.changed && m.visible_count() == 1);
    }

    #[test]
    fn the_version_decides_the_encoding_and_a_delete_forgets_everything_of_the_icon() {
        let mut m = Model::default();
        m.apply(&packet(NIM_ADD, |_| {}), Some(img(1)), 77);
        let v = m.apply(&packet(NIM_SETVERSION, |s| s.version_or_timeout = 4), None, 0);
        assert!(v.changed, "the callback encoding is part of what the popover uses");
        assert_eq!(m.views()[0].version, 4);
        let d = m.apply(&packet(NIM_DELETE, |_| {}), None, 0);
        assert_eq!((d.outcome, d.changed), (Outcome::Deleted, true));
        assert!(m.views().is_empty() && m.is_empty() && m.pids().is_empty());
        assert!(m.images.is_empty());
    }

    #[test]
    fn icons_of_a_window_that_is_gone_are_removed_and_the_others_stay() {
        let mut m = Model::default();
        for (hwnd, uid) in [(10isize, 1u32), (10, 2), (20, 1)] {
            m.apply(&packet(NIM_ADD, |s| {
                s.hwnd = hwnd;
                s.uid = uid;
            }), Some(img(uid as u8)), hwnd as u32);
        }
        assert!(!m.prune(|_| true), "everything alive: nothing changed");
        assert!(m.prune(|h| h != 10));
        assert_eq!(m.views().iter().map(|v| (v.hwnd, v.uid)).collect::<Vec<_>>(), [(20, 1)]);
        assert_eq!((m.images.len(), m.pids()), (1, vec![20]), "pictures and processes of the removed ones go too");
    }

    #[test]
    fn a_process_that_ended_takes_its_icons_with_it() {
        let mut m = Model::default();
        m.apply(&packet(NIM_ADD, |s| s.hwnd = 10), Some(img(1)), 500);
        m.apply(&packet(NIM_ADD, |s| s.hwnd = 20), Some(img(2)), 600);
        m.apply(&packet(NIM_ADD, |s| {
            s.hwnd = 30;
            s.uid = 9;
        }), Some(img(3)), 500);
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
        m.apply(&packet(NIM_ADD, |_| {}), Some(img(1)), 1);
        let a = m.views();
        let b = m.views();
        assert_eq!(a, b);
        let mut c = b.clone();
        c[0].image = Some(Arc::new(Image::new(1, 1, vec![2, 2, 2, 255])));
        assert_ne!(a, c);
        assert_ne!(Image::new(1, 2, vec![0; 8]).hash, Image::new(2, 1, vec![0; 8]).hash, "the size is part of the hash");
    }
}
