//! `launcher.*` (`docs/start-launcher.md` 9): the search-first Start launcher. Every key stays on this machine, never in
//! presets: a pasted preset must never install a keyboard hook or carry someone's pins.

use crate::{Pin, WebEngine};

/// `launcher.*`. Off in the code defaults (a settings file without the keys keeps Windows' Start), on in the release
/// defaults (`defaults/settings.json`, written for a new install).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launcher {
    /// The logo, the dock's Start item and (with `win_key`) the keyboard open the dbb launcher.
    pub enabled: bool,
    /// Win alone and Ctrl+Esc open it (the keyboard hook). Counts only while `enabled`.
    pub win_key: bool,
    /// Files from the Windows Search index.
    pub file_search: bool,
    /// The Recent section.
    pub recent_files: bool,
    /// Learn from picks. Off deletes what was learned.
    pub history: bool,
    /// Open windows in the search (`docs/launcher-extras.md` 6).
    pub windows: bool,
    /// The four prefixes `>`, `kill`, `?` and `=` (`docs/launcher-extras.md` 3).
    pub commands: bool,
    /// The engine of `?`. Counts only while `commands` is on.
    pub web_engine: WebEngine,
    /// The launcher's own pins. `None` is "absent from the file" (the first panel open copies `dock.pinned` once);
    /// `Some(vec![])` is an empty list that the user owns.
    pub pinned: Option<Vec<Pin>>,
}

impl Default for Launcher {
    fn default() -> Self {
        Self {
            enabled: false,
            win_key: true,
            file_search: true,
            recent_files: true,
            history: true,
            windows: true,
            commands: true,
            web_engine: WebEngine::default(),
            pinned: None,
        }
    }
}
