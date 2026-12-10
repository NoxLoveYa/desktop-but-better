//! What the launcher can search and pin: the folded text, the instant search entries, the catalog, pins, documents and
//! the facts the ranking reads (`docs/start-launcher.md` §10).

use crate::intent::{ProcRef, Target};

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
    /// An open window (`launcher-extras.md` §2).
    Window,
    /// A `>` run row or a program completion (§3.2).
    Command,
    /// A program or process of the kill mode (§3.3).
    Process,
    /// The web search row (§3.4).
    Web,
}

/// The web search engine (`launcher.web_engine`, §3.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Engine {
    #[default]
    DuckDuckGo,
    Google,
    Bing,
    Brave,
    Startpage,
}

/// One open window, built by the shell from the window model (`launcher-extras.md` §2.1.1).
#[derive(Clone, Debug, PartialEq)]
pub struct WinItem {
    /// The window handle as a number.
    pub hwnd: i64,
    /// The window title; the app name when the window has none.
    pub title: String,
    /// The app's display name.
    pub app: String,
    /// `"app:<id>"` of the linked catalog app (§2.1.2).
    pub app_key: Option<String>,
    /// What the icon worker draws.
    pub icon: Option<Target>,
    /// `"Monitor 2"`; `""` with one monitor.
    pub place: String,
    pub minimized: bool,
    pub elevated: bool,
}

/// One program (its processes grouped by image) or one process (`kill <pid>`), `launcher-extras.md` §3.3.2.
#[derive(Clone, Debug, PartialEq)]
pub struct ProcItem {
    /// `"proc:<image path lower-case>"` or `"pid:<pid>"`.
    pub key: String,
    pub name: String,
    /// The image file name, `"chrome.exe"`.
    pub image: String,
    pub path: Option<String>,
    pub procs: Vec<ProcRef>,
    /// Bytes, summed over the processes.
    pub memory: Option<u64>,
    /// Tracked top-level windows of these processes.
    pub windows: usize,
    /// The processes among `procs` that run elevated; the others dbb ends itself (§3.3.3).
    pub admin: Vec<ProcRef>,
}

impl ProcItem {
    /// Some process runs elevated: the row says "Administrator".
    pub fn has_admin(&self) -> bool {
        !self.admin.is_empty()
    }

    /// Every process runs elevated: nothing of this row can be asked or ended without a Windows prompt.
    pub fn all_admin(&self) -> bool {
        self.has_admin() && self.admin.len() == self.procs.len()
    }

    /// The processes that do not run elevated.
    pub fn normal(&self) -> Vec<ProcRef> {
        let normal = |p: &&ProcRef| !self.admin.contains(p);
        self.procs.iter().filter(normal).copied().collect()
    }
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
    /// Search open windows (`launcher.windows`).
    pub windows: bool,
    /// The `>`, `kill `, `?` commands (`launcher.commands`).
    pub commands: bool,
    /// The engine of the `?` search.
    pub engine: Engine,
}
