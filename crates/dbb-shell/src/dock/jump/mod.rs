//! Jump lists in the dock icon menu: model and worker (`docs/dock-extras.md` 3, package JL2).
//!
//! - [`candidates`]: the AppIDs to try for an app, in order (3.2). Pure.
//! - [`sections`]: the sources of `dbb_win::jumplist` in, the menu's [`JumpList`] out (3.4). Pure.
//! - [`wait`]: the 150 ms budget of a menu that waits for the answer (3.8). Pure, on a clock the caller passes in.
//! - [`cache`]: the answers per AppID, keyed by the write times of the two files (3.8). Pure.
//! - [`worker`]: the `dbb-jump` STA thread: read, cache, answer (2.3, 3.8).
//! - [`open`]: what a pick does (3.6), on a short-lived STA thread.
//!
//! JL3 (`menus`, `dock::menus`) and X9 call into this module; no item here reads a path or an item name into a log line.

pub mod cache;
pub mod candidates;
pub mod open;
pub mod sections;
pub mod wait;
pub mod worker;

pub use dbb_win::jumplist::Known;

/// What a pick on a row does (3.6).
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(dead_code)] // first caller: JL3
pub enum OpenSpec {
    /// A task or a custom link: start `target` with `args` in `dir`, or activate the packaged app `aumid`.
    Task {
        target: Option<String>,
        args: Option<String>,
        dir: Option<String>,
        aumid: Option<String>,
    },
    /// A document: open it with the app that owns the list, else with its default handler.
    Document { parsing_name: String },
    /// A folder: Explorer opens it.
    Folder { parsing_name: String },
}

#[allow(dead_code)] // first caller: JL3
impl OpenSpec {
    /// The item's parsing name; `None` for a task that has none.
    pub fn parsing_name(&self) -> Option<&str> {
        match self {
            Self::Document { parsing_name } | Self::Folder { parsing_name } => Some(parsing_name),
            Self::Task { target, .. } => target.as_deref(),
        }
    }
}

/// One row of a jump list section.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(dead_code)] // first caller: JL3
pub struct JumpItem {
    /// What the row shows.
    pub label: String,
    /// The type for the row icon (`IconKey::for_type`), lower case with the dot; `None` for a folder or a task.
    pub ext: Option<String>,
    /// What a pick does.
    pub open: OpenSpec,
    /// Recent and Frequent rows: "Remove from this list" works. Pinned, custom and task rows: no.
    pub removable: bool,
    /// The row is a pinned item (the menu draws the pin glyph).
    pub pinned: bool,
}

/// Which part of a jump list a section is.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(dead_code)] // first caller: JL3
pub enum SectionKind {
    Pinned,
    Known(Known),
    /// One of the app's own categories.
    Custom,
    Tasks,
}

/// A titled run of rows.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(dead_code)] // first caller: JL3
pub struct Section {
    pub kind: SectionKind,
    pub title: String,
    pub items: Vec<JumpItem>,
}

/// The sections of one app, top to bottom; empty sections are never in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[allow(dead_code)] // first caller: JL3
pub struct JumpList {
    pub sections: Vec<Section>,
}

#[allow(dead_code)] // first caller: JL3
impl JumpList {
    /// No row at all: the menu is as it was before jump lists.
    pub fn is_empty(&self) -> bool {
        self.sections.is_empty()
    }
}

#[cfg(test)]
mod tests;
