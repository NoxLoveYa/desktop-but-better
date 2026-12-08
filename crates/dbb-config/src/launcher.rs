//! `launcher.*` (`docs/start-launcher.md` 9): the search-first Start launcher. Every key stays on this machine, never in
//! presets: a pasted preset must never install a keyboard hook or carry someone's pins.

use crate::Pin;

/// `launcher.*`. Off in the code defaults (a settings file without the keys keeps Windows' Start), on in the release
/// defaults (`defaults/settings.json`, written for a new install).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launcher {
    /// The logo, the dock's Start item and (with `win_key`) the keyboard open the dbb launcher.
    pub enabled: bool,
    /// Win alone and Ctrl+Esc open it (the keyboard hook). Counts only while `enabled`.
    pub win_key: bool,
    /// Win and Ctrl+Esc open it over a fullscreen app (a game) too. Counts only while `enabled` and `win_key`. Off: the
    /// Win key is Windows' there. On: dbb sends a key into the game on each Win press, which anti-cheat can see.
    pub in_fullscreen: bool,
    /// Files from the Windows Search index.
    pub file_search: bool,
    /// The Recent section.
    pub recent_files: bool,
    /// Learn from picks. Off deletes what was learned.
    pub history: bool,
    /// The launcher's own pins. `None` is "absent from the file" (the first panel open copies `dock.pinned` once);
    /// `Some(vec![])` is an empty list that the user owns.
    pub pinned: Option<Vec<Pin>>,
}

impl Default for Launcher {
    fn default() -> Self {
        Self {
            enabled: false,
            win_key: true,
            in_fullscreen: false,
            file_search: true,
            recent_files: true,
            history: true,
            pinned: None,
        }
    }
}
