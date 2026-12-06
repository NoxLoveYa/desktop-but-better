//! The model's side of the saved icons (`dbb_win::tray::saved`): what is written while the host runs, when it is worth
//! writing, and putting an icon back at the start.

use std::sync::Arc;

use dbb_win::tray::saved::{Picture, SavedIcon, SavedSet, MAX_ICONS};
use dbb_win::tray::table::{restore_key, Icon, IconKey, Outcome};

use super::{fnv, Applied, Image, Model};

impl Model {
    /// The icons that can be put back after a restart: a window, a callback and an owner process whose executable is known.
    /// The tip is whatever it is now; the picture is the one held, shrunk to what the file keeps.
    pub fn saved_set(&self) -> SavedSet {
        let Some(exe_of) = self.exe_of else {
            return SavedSet::default();
        };
        let icons = self
            .table
            .ordered()
            .into_iter()
            .filter(|i| i.hwnd != 0 && i.callback_msg != 0 && i.owner_pid != 0)
            .filter_map(|i| {
                let exe = exe_of(i.owner_pid)?;
                let guid = match i.key {
                    IconKey::Guid(g) => Some(g),
                    IconKey::Id { .. } => None,
                };
                let picture = self
                    .images
                    .get(&i.key)
                    .and_then(|m| Picture::fit(m.w, m.h, &m.rgba));
                Some(SavedIcon {
                    hwnd: i.hwnd,
                    uid: i.uid,
                    pid: i.owner_pid,
                    exe,
                    guid,
                    callback_msg: i.callback_msg,
                    version: i.version,
                    state: i.state,
                    show_tip: i.show_tip,
                    tip: i.tip.clone(),
                    picture,
                })
            })
            .take(MAX_ICONS)
            .collect();
        SavedSet { icons }
    }

    /// What the saved set says about `i`, as one number: everything the restore needs except the tip (an app that changes its
    /// tip with every track would make a write for each).
    fn saved_signature(&self, i: &Icon) -> u64 {
        let mut b = Vec::with_capacity(64);
        b.extend((i.hwnd as i64).to_le_bytes());
        for n in [i.uid, i.owner_pid, i.version, i.callback_msg, i.state] {
            b.extend(n.to_le_bytes());
        }
        b.push(u8::from(i.show_tip));
        if let IconKey::Guid(g) = &i.key {
            b.extend(g);
        }
        b.extend(self.images.get(&i.key).map_or(0, |m| m.hash).to_le_bytes());
        fnv(&b)
    }

    /// Notes that the saved set is not what was last taken for writing (an icon came, went, or changed what the restore
    /// needs). Called after every change of the table.
    pub(super) fn note_saved_change(&mut self) {
        let sig = self
            .table
            .sorted()
            .into_iter()
            .fold(self.table.len() as u64, |acc, i| {
                acc.wrapping_add(self.saved_signature(i))
            });
        if sig != self.saved_sig {
            self.saved_sig = sig;
            self.saved_dirty = true;
        }
    }

    /// The saved set changed since it was last taken: there is something to write.
    pub fn saved_dirty(&self) -> bool {
        self.saved_dirty
    }

    /// The restore pass looked at the saved list: it is written again from what is held now, so the entries that did not come
    /// back leave it.
    pub fn mark_saved_dirty(&mut self) {
        self.saved_dirty = true;
    }

    /// The text of the saved file when the set changed (and the change is taken), else `None`. After [`clear`](Self::clear)
    /// it is the set as it was when the model was cleared, once.
    pub fn take_saved_text(&mut self) -> Option<String> {
        if self.saved_dirty {
            self.saved_dirty = false;
            self.parked = None;
            return Some(self.saved_set().to_json());
        }
        self.parked.take()
    }

    /// The text of a change not written yet, for [`clear`](Self::clear) to keep (the host is ending: it writes it last).
    pub(super) fn unsaved_text(&mut self) -> Option<String> {
        if self.saved_dirty {
            Some(self.saved_set().to_json())
        } else {
            self.parked.take()
        }
    }

    /// Whether the icon `s` may be put back (see `IconTable::can_restore`).
    pub fn can_restore(&self, s: &SavedIcon) -> bool {
        self.table.can_restore(s)
    }

    /// Puts the icon `s` back with its saved picture `image` (`None`: it had none). The caller checked that the window, the
    /// process and the executable are the saved ones and that explorer holds the icon.
    pub fn restore(&mut self, s: &SavedIcon, image: Option<Arc<Image>>) -> Applied {
        let before = self.views();
        let outcome = self.table.restore(s);
        if outcome == Outcome::Added {
            let key = restore_key(s);
            self.identify(&key);
            if let Some(img) = image {
                self.images.insert(key, img);
            }
            self.note_saved_change();
        }
        Applied {
            outcome,
            changed: self.views() != before,
            idle_pid: None,
        }
    }
}
