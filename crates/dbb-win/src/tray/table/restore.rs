//! Putting an icon back from the last run's list (`tray::saved`): the table's side of the restore at the host's start.

use super::{Icon, IconKey, IconTable, Outcome, MAX_ICONS};
use crate::tray::saved::SavedIcon;

/// The key the icon `s` has: its GUID when it has one, else window and id.
pub fn restore_key(s: &SavedIcon) -> IconKey {
    match s.guid {
        Some(g) if g != [0; 16] => IconKey::Guid(g),
        _ => IconKey::Id {
            hwnd: s.hwnd,
            uid: s.uid,
        },
    }
}

impl IconTable {
    /// Whether `s` may be put back: no icon has its key or its window and id (the app added it again meanwhile), and the app
    /// did not delete it lately (a key in the deleted block, by its own key or by window and id).
    pub fn can_restore(&self, s: &SavedIcon) -> bool {
        let key = restore_key(s);
        !self.icons.contains_key(&key)
            && !self
                .icons
                .values()
                .any(|i| i.hwnd == s.hwnd && i.uid == s.uid)
            && !self.was_deleted(s)
    }

    /// Whether the app deleted `s` lately (its key, or its window and id, is in the deleted block).
    pub fn was_deleted(&self, s: &SavedIcon) -> bool {
        let by_id = IconKey::Id {
            hwnd: s.hwnd,
            uid: s.uid,
        };
        self.deleted.contains(&restore_key(s)) || self.deleted.contains(&by_id)
    }

    /// Puts the icon `s` back, as an add from its process `s.pid`: [`Outcome::Added`], at its saved version unless the same
    /// process set another one meanwhile (an earlier `NIM_SETVERSION` for an icon we did not hold). The caller made sure the
    /// window, the process and the executable are the saved ones: the table cannot know.
    /// [`Outcome::UnknownIcon`] (nothing changed) when [`can_restore`](Self::can_restore) says no.
    pub fn restore(&mut self, s: &SavedIcon) -> Outcome {
        if !self.can_restore(s) {
            return Outcome::UnknownIcon;
        }
        if self.icons.len() >= MAX_ICONS {
            return Outcome::TableFull;
        }
        let key = restore_key(s);
        let newer = self.take_version(&key, s.pid);
        self.next_seq += 1;
        self.icons.insert(
            key.clone(),
            Icon {
                key,
                hwnd: s.hwnd,
                uid: s.uid,
                version: if newer != 0 { newer } else { s.version },
                callback_msg: s.callback_msg,
                hicon: 0,
                tip: s.tip.clone(),
                state: s.state,
                show_tip: s.show_tip,
                seq: self.next_seq,
                owner_pid: s.pid,
            },
        );
        Outcome::Added
    }
}
