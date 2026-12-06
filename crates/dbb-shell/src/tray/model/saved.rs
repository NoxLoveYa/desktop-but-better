//! The model's side of the saved icons (`dbb_win::tray::saved`): what is written while the host runs, when it is worth
//! writing, and putting an icon back at the start.
//!
//! The lock of the model is held only to copy plain data out ([`SavedDraft`]); the executable lookups, the shrinking of the
//! pictures, base64 and JSON are made from the draft afterwards ([`SavedDraft::finish`]).

use std::sync::Arc;

use dbb_win::tray::order::Identity;
use dbb_win::tray::saved::{Picture, SavedIcon, SavedSet, MAX_ICONS};
use dbb_win::tray::table::{restore_key, Icon, IconKey, Outcome};

use super::{fnv, Applied, Image, Model};

/// One held icon as the model has it: plain data, copied under the lock.
struct Draft {
    hwnd: isize,
    uid: u32,
    pid: u32,
    /// The executable when the model knew it already (the identity of an icon without a GUID holds it, lower case); else it
    /// is asked of the process outside the lock.
    exe: Option<String>,
    guid: Option<[u8; 16]>,
    callback_msg: u32,
    version: u32,
    state: u32,
    show_tip: bool,
    tip: String,
    image: Option<Arc<Image>>,
}

/// What the saved file says, copied out of the model: the held icons that can be put back, and the entries of the last run
/// the restore pass has not decided yet ([`Model::carry`]).
pub struct SavedDraft {
    icons: Vec<Draft>,
    exe_of: Option<fn(u32) -> Option<String>>,
    carried: Vec<SavedIcon>,
}

/// Whether `a` and `b` name the same icon (its key, or its window and id).
fn same_icon(a: &SavedIcon, b: &SavedIcon) -> bool {
    restore_key(a) == restore_key(b) || (a.hwnd == b.hwnd && a.uid == b.uid)
}

impl SavedDraft {
    /// The set to write: the held icons with their executable and a picture shrunk to what the file keeps, then the carried
    /// entries that are not held, at most [`MAX_ICONS`]. Asks the system for executables: not under the model's lock.
    pub fn finish(self) -> SavedSet {
        let exe_of = self.exe_of;
        let mut icons: Vec<SavedIcon> = self
            .icons
            .into_iter()
            .filter_map(|d| {
                let exe = match d.exe {
                    Some(e) => e,
                    None => exe_of?(d.pid)?,
                };
                Some(SavedIcon {
                    hwnd: d.hwnd,
                    uid: d.uid,
                    pid: d.pid,
                    exe,
                    guid: d.guid,
                    callback_msg: d.callback_msg,
                    version: d.version,
                    state: d.state,
                    show_tip: d.show_tip,
                    tip: d.tip,
                    picture: d.image.and_then(|m| Picture::fit(m.w, m.h, &m.rgba)),
                })
            })
            .take(MAX_ICONS)
            .collect();
        for c in self.carried {
            if icons.len() >= MAX_ICONS {
                break;
            }
            if !icons.iter().any(|i| same_icon(i, &c)) {
                icons.push(c);
            }
        }
        SavedSet { icons }
    }

    /// The text of the file ([`finish`](Self::finish), then JSON).
    pub fn into_text(self) -> String {
        self.finish().to_json()
    }
}

impl Model {
    /// The icons that can be put back after a restart, copied as plain data: a window, a callback and an owner process. The
    /// tip is whatever it is now; the picture is the one held.
    pub fn saved_draft(&self) -> SavedDraft {
        let icons = match self.exe_of {
            None => Vec::new(),
            Some(_) => self
                .table
                .ordered()
                .into_iter()
                .filter(|i| i.hwnd != 0 && i.callback_msg != 0 && i.owner_pid != 0)
                .map(|i| Draft {
                    hwnd: i.hwnd,
                    uid: i.uid,
                    pid: i.owner_pid,
                    exe: match self.identities.get(&i.key) {
                        Some(Identity::Exe { path, .. }) => Some(path.clone()),
                        _ => None,
                    },
                    guid: match i.key {
                        IconKey::Guid(g) => Some(g),
                        IconKey::Id { .. } => None,
                    },
                    callback_msg: i.callback_msg,
                    version: i.version,
                    state: i.state,
                    show_tip: i.show_tip,
                    tip: i.tip.clone(),
                    image: self.images.get(&i.key).cloned(),
                })
                .collect(),
        };
        SavedDraft {
            icons,
            exe_of: self.exe_of,
            carried: self.carried.clone(),
        }
    }

    /// The set that would be written now (tests; the host builds it from a draft, outside the lock).
    #[cfg(test)]
    pub fn saved_set(&self) -> SavedSet {
        self.saved_draft().finish()
    }

    /// What the saved set says about `i`, as one number: everything the restore needs except the tip (an app that changes its
    /// tip with every track would make a write for each) and the picture itself (an animated icon would make one every
    /// second): only whether there is one.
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
        b.push(u8::from(self.images.contains_key(&i.key)));
        fnv(&b)
    }

    /// Notes that the saved set is not what was last taken for writing (an icon came, went, or changed what the restore
    /// needs), and what the pictures look like now (for [`take_saved`](Self::take_saved) at the end). Called after every
    /// change of the table.
    pub(super) fn note_saved_change(&mut self) {
        let (sig, pics) = self.table.sorted().into_iter().fold(
            (self.table.len() as u64, 0u64),
            |(sig, pics), i| {
                (
                    sig.wrapping_add(self.saved_signature(i)),
                    pics.wrapping_add(self.images.get(&i.key).map_or(0, |m| m.hash)),
                )
            },
        );
        self.pic_sig = pics;
        if sig != self.saved_sig {
            self.saved_sig = sig;
            self.saved_dirty = true;
        }
    }

    /// The saved set changed since it was last taken: there is something to write.
    pub fn saved_dirty(&self) -> bool {
        self.saved_dirty
    }

    /// The icons of the last run the restore pass has not decided yet: they stay in what is written until it decides
    /// ([`forget_carried`](Self::forget_carried)), so a host that ends first, or a pass that runs out of time or finds explorer
    /// silent, does not lose them. Does not make the set dirty (the file has them already).
    pub fn carry(&mut self, icons: &[SavedIcon]) {
        self.carried = icons.iter().take(MAX_ICONS).cloned().collect();
    }

    /// The pass decided `s` (put back, or no longer to be put back): it leaves the carried entries, and the file is written
    /// again.
    pub fn forget_carried(&mut self, s: &SavedIcon) {
        let before = self.carried.len();
        self.carried
            .retain(|c| !(c.hwnd == s.hwnd && c.uid == s.uid && c.guid == s.guid));
        if self.carried.len() != before {
            self.saved_dirty = true;
        }
    }

    /// The draft of the saved file when the set changed (and the change is taken), else `None`. `last`: the host is ending,
    /// so a picture that changed since the last write counts too (a picture alone is never a reason to write while the host
    /// runs). After [`clear`](Self::clear) it is the set as it was when the model was cleared, once.
    pub fn take_saved(&mut self, last: bool) -> Option<SavedDraft> {
        if self.saved_dirty || (last && self.pic_sig != self.pic_taken) {
            self.saved_dirty = false;
            self.pic_taken = self.pic_sig;
            self.parked = None;
            return Some(self.saved_draft());
        }
        self.parked.take()
    }

    /// The text [`take_saved`](Self::take_saved) gives while the host runs.
    #[cfg(test)]
    pub fn take_saved_text(&mut self) -> Option<String> {
        self.take_saved(false).map(|d| d.into_text())
    }

    /// The draft of a change not written yet, for [`clear`](Self::clear) to keep (the host is ending: it writes it last).
    pub(super) fn unsaved_draft(&mut self) -> Option<SavedDraft> {
        if self.saved_dirty || self.pic_sig != self.pic_taken {
            Some(self.saved_draft())
        } else {
            self.parked.take()
        }
    }

    /// Whether the icon `s` may be put back (see `IconTable::can_restore`).
    pub fn can_restore(&self, s: &SavedIcon) -> bool {
        self.table.can_restore(s)
    }

    /// Whether the app deleted the icon `s` lately (see `IconTable::was_deleted`).
    pub fn was_deleted(&self, s: &SavedIcon) -> bool {
        self.table.was_deleted(s)
    }

    /// Puts the icon `s` back with its saved picture `image` (`None`: it had none). The caller checked that the window, the
    /// process and the executable are the saved ones.
    pub fn restore(&mut self, s: &SavedIcon, image: Option<Arc<Image>>) -> Applied {
        let before = self.views();
        let outcome = self.table.restore(s);
        if outcome == Outcome::Added {
            let key = restore_key(s);
            self.identify(&key);
            if let Some(img) = image {
                self.images.insert(key, img);
            }
            self.forget_carried(s);
            self.note_saved_change();
        }
        Applied {
            outcome,
            changed: self.views() != before,
            idle_pid: None,
        }
    }
}
