//! What the launcher can search and pin: the folded text, the instant search entries, the catalog, pins, documents and
//! the facts the ranking reads (`docs/start-launcher.md` §10).

use crate::intent::Target;

/// `fold::fold` output (§4.1): the text with marks dropped and lower-cased, and where each word starts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Folded {
    pub text: String,
    pub word_starts: Vec<u32>,
}

/// What an entry or a row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    App,
    Setting,
    ControlPanel,
    Place,
    Action,
    Recent,
    File,
    Calc,
}

/// One instant search item.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// `"app:<id>"`, `"set:<ms-settings uri>"`, `"cpl:<parsing name>"`, `"place:<place id>"`,
    /// `"act:<action id>"`.
    pub key: String,
    pub kind: Kind,
    pub name: String,
    pub folded: Folded,
    pub keywords: Vec<Folded>,
    /// The second text: `"Settings"`, `"Control Panel"`, `"Folder"`, `"Home folder"` or `"System"` for places, `""` for apps.
    pub detail: String,
    /// What Enter opens.
    pub launch: Target,
    /// A file path for "Run as administrator" and "Open file location" (apps only).
    pub admin_path: Option<String>,
}

/// Apps, settings, Control Panel items and actions; immutable, shared in an `Arc`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catalog {
    pub entries: Vec<Entry>,
}

/// A pin.
#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub key: String,
    pub name: String,
    pub launch: Target,
    pub admin_path: Option<String>,
}

/// A recent file or a file hit.
#[derive(Clone, Debug, PartialEq)]
pub struct Doc {
    pub path: String,
    pub name: String,
    pub folder: String,
    pub type_text: String,
    /// FILETIME.
    pub modified: i64,
    pub is_folder: bool,
}

/// What the ranking and the sections need to know about the world.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Facts {
    pub updates_pending: bool,
    pub file_search: bool,
    pub recent: bool,
    pub history: bool,
    pub decimal: char,
    pub now_day: u32,
    pub apps_loaded: bool,
}
