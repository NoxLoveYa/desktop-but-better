//! What the tray host knows, as pure data (no window, no handle is touched): the icon table of `dbb_win::tray`, the picture
//! of each icon, which process each icon's window belongs to, and the list the popover shows.
//!
//! The host's thread writes it (one `NIM_*` call at a time, under the lock of `tray`), the UI thread reads copies
//! ([`Model::views`]). A change is reported as "the visible list is not what it was", so the UI is woken only for what it
//! can show.

use std::collections::HashMap;
use std::sync::Arc;

use dbb_win::tray::{
    order::{Identity, OrderBook},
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
    /// The last tip logged of each icon explorer owns ([`Model::note_explorer_icon`]).
    explorer_tips: std::sync::Mutex<HashMap<IconKey, String>>,
    /// The remembered order of the icons across restarts (`dbb_win::tray::order`); survives [`clear`](Self::clear).
    order: OrderBook,
    /// The identity of each icon held, decided when it was added (the executable is asked of the process once).
    identities: HashMap<IconKey, Identity>,
    /// The executable path of a process, for [`Identity::of`]; `None`: no icon without a GUID has an identity (the model
    /// alone touches no handle).
    exe_of: Option<fn(u32) -> Option<String>>,
    /// What the saved set looked like when it last changed (`saved.rs`), whether it changed since it was taken, and the draft of a
    /// change that [`clear`](Self::clear) kept for the host's last write.
    saved_sig: u64,
    saved_dirty: bool,
    parked: Option<SavedDraft>,
    /// What the pictures looked like now and when the set was last taken (they alone never make a write, but the last one does).
    pic_sig: u64,
    pic_taken: u64,
    /// The entries of the last run's file the restore pass has not decided yet: they stay in what is written.
    carried: Vec<dbb_win::tray::saved::SavedIcon>,
}

impl Model {
    /// A model that starts with the remembered order `order` (loaded once, at the start of the process).
    pub fn with_order(order: OrderBook) -> Self {
        Self {
            order,
            ..Self::default()
        }
    }

    /// Sets how a process's executable path is found, for the identity of an icon that has no GUID.
    pub fn set_exe_resolver(&mut self, exe_of: fn(u32) -> Option<String>) {
        self.exe_of = Some(exe_of);
    }

    /// The order changed since it was last taken: there is something to save.
    pub fn order_dirty(&self) -> bool {
        self.order.is_dirty()
    }

    /// The text of the order file when the order changed (and the change is taken), else `None`.
    pub fn take_order_text(&mut self) -> Option<String> {
        self.order.take_dirty()
    }

    /// Decides the identity of the icon `key` that was just added and notes it: a known identity keeps its place, a new one
    /// goes after the known ones.
    fn identify(&mut self, key: &IconKey) {
        self.identities.remove(key);
        let Some(icon) = self.table.get(key) else {
            return;
        };
        let exe = match (key, self.exe_of) {
            (IconKey::Id { .. }, Some(f)) if icon.owner_pid != 0 => f(icon.owner_pid),
            _ => None,
        };
        if let Some(id) = Identity::of(key, icon.uid, exe.as_deref()) {
            self.order.note(id.clone());
            self.identities.insert(key.clone(), id);
        }
    }

    /// The place of `i` in the remembered order (`None`: its identity is not known).
    fn rank(&self, i: &Icon) -> Option<usize> {
        self.identities
            .get(&i.key)
            .and_then(|id| self.order.rank(id))
    }

    /// Names the shell's process, whose volume icon is not listed ([`is_explorer_volume`]).
    pub fn set_explorer_pid(&mut self, pid: u32) {
        self.explorer_pid = pid;
    }

    /// Sets the check of a window's class for [`is_explorer_volume`].
    pub fn set_shell_window_check(&mut self, check: fn(isize) -> bool) {
        self.shell_window = Some(check);
    }

    /// Logs an icon explorer owns (its uid, window, callback and tip) at `debug`, once for each tip it carries. The uid of
    /// explorer's microphone icon is not known yet (`docs/audio-items.md` 12.7, D7): hovering the microphone while an app
    /// captures puts its tip in the log, and the uid next to it is the one to hide. Nothing is logged for other owners,
    /// and nothing is done (no lock, no copy of the tip) unless debug logging is on.
    fn note_explorer_icon(&self, i: &Icon) {
        if self.explorer_pid == 0
            || i.owner_pid != self.explorer_pid
            || !log::log_enabled!(log::Level::Debug)
        {
            return;
        }
        let Ok(mut seen) = self.explorer_tips.lock() else {
            return;
        };
        if seen.get(&i.key).is_some_and(|t| *t == i.tip) {
            return;
        }
        seen.insert(i.key.clone(), i.tip.clone());
        log::debug!(
            "tray: explorer icon pid {} hwnd {:#x} uid {} callback {:#x} tip {:?}",
            i.owner_pid,
            i.hwnd,
            i.uid,
            i.callback_msg,
            i.tip
        );
    }

    /// Whether the list leaves `i` out: explorer's volume icon, logged once with its tip when it is first left out.
    fn hides(&self, i: &Icon) -> bool {
        self.note_explorer_icon(i);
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
                log::info!(
                    "tray: explorer's volume icon is left out of the bar (pid {} uid {} tip {:?}); the speaker item is the control",
                    i.owner_pid,
                    i.uid,
                    i.tip
                );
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
        self.run(p, image, |t| t.apply_from(p, pid, alive))
    }

    /// Adopts the icon of a `NIM_MODIFY` the table found [`Outcome::Adoptable`], once explorer said it holds the icon (see
    /// `IconTable::adopt`). Arguments as for [`apply`](Self::apply); `image` is the picture of the call.
    pub fn adopt(&mut self, p: &Packet, image: Option<Arc<Image>>, pid: u32) -> Applied {
        self.run(p, image, |t| t.adopt(p, pid))
    }

    /// One call on the table (`act`) and what follows for the pictures and the report.
    fn run(
        &mut self,
        p: &Packet,
        image: Option<Arc<Image>>,
        act: impl FnOnce(&mut IconTable) -> Outcome,
    ) -> Applied {
        let before = self.views();
        let key = self.table.key_for(p);
        let owner_before = self
            .table
            .get(&key)
            .map(|i| i.owner_pid)
            .filter(|o| *o != 0);
        let outcome = act(&mut self.table);
        match outcome {
            Outcome::Added | Outcome::Modified => {
                // A replaced icon (its owner was gone) starts without the old picture.
                if outcome == Outcome::Added {
                    self.images.remove(&key);
                    self.identify(&key);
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
                self.identities.remove(&key);
            }
            _ => {}
        }
        self.note_saved_change();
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

    /// The visible icons in the remembered order; the ones without a remembered place after them, in the order apps added them.
    pub fn views(&self) -> Vec<IconView> {
        self.table
            .visible_by(|i| self.rank(i))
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
        // What it said about icons we never got (`NIM_SETVERSION` calls) goes with it.
        self.table.forget_pid(pid);
        self.after_removal();
        self.views() != before
    }

    /// Whether process `pid` owns an icon.
    pub fn owns(&self, pid: u32) -> bool {
        self.table.owned_by(pid)
    }

    /// Forgets every icon (the host stops: apps add their icons to explorer again). The remembered order stays, with how
    /// executables are found: it is what puts the icons back in place when they come again.
    pub fn clear(&mut self) {
        let exe_of = self.exe_of;
        let parked = self.unsaved_draft();
        *self = Self::with_order(std::mem::take(&mut self.order));
        self.exe_of = exe_of;
        self.parked = parked;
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
        self.identities.retain(|k, _| table.get(k).is_some());
        self.note_saved_change();
    }
}

#[cfg(test)]
mod order_tests;
mod saved;
pub use saved::SavedDraft;
#[cfg(test)]
mod saved_tests;
#[cfg(test)]
mod tests;
