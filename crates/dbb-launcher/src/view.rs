//! What the panel shows: the one `View` value the model produces and the paint code reads
//! (`docs/start-launcher.md` §10).

use crate::catalog::{Engine, Kind, Tile};
use crate::intent::{Intent, Target};

/// The groups of the results list and of the empty state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    TopHit,
    Calc,
    Apps,
    Windows,
    Settings,
    Places,
    Actions,
    Files,
    Pinned,
    Recent,
    /// The run row and its completions (`launcher-extras.md` §3.2).
    Run,
    /// The programs of the kill mode (§3.3).
    Processes,
    /// The web search row (§3.4).
    Web,
}

/// One result row.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub section: Section,
    pub key: String,
    pub kind: Kind,
    pub title: String,
    pub detail: String,
    pub icon: Option<Target>,
    /// The first Enter of a power action was given; the second one acts.
    pub armed: bool,
}

/// The three items of the footer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FooterItem {
    Account,
    WindowsStart,
    Power,
}

/// What has the keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Field,
    Row(usize),
    Tile(usize),
    Footer(FooterItem),
}

/// One line of a context or power menu.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuItem {
    pub label: String,
    pub intent: Intent,
    pub enabled: bool,
}

/// An open menu level.
#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    pub anchor: Focus,
    pub items: Vec<MenuItem>,
    pub selected: Option<usize>,
}

/// The text shown instead of a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hint {
    NoPins,
    LoadingApps,
    NoResults,
}

/// The one-line text of a command mode (`launcher-extras.md` §3.6): what the mode is, what it needs, why it failed.
#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    /// The list of the prefixes.
    Prefixes,
    /// "kill" typed without its space.
    KillWord,
    Run,
    Kill,
    Web(Engine),
    Calc,
    ReadingProcesses,
    NeedsAdmin,
    /// A program with elevated and normal processes: the normal ones were ended, the elevated ones need the prompt.
    EndedMixed,
    PressEnterToRun,
    RunFailed(String),
    EndFailed(String),
}

/// Everything the panel paints.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub query: String,
    /// UTF-16 units (field model).
    pub caret: usize,
    /// UTF-16 units (field model).
    pub anchor: usize,
    pub rows: Vec<Row>,
    pub tiles: Vec<Tile>,
    pub first_row: usize,
    pub focus: Option<Focus>,
    pub hint: Option<Hint>,
    pub files_pending: bool,
    pub updates_pending: bool,
    pub user: String,
    pub menu: Option<Menu>,
    pub note: Option<Note>,
}
