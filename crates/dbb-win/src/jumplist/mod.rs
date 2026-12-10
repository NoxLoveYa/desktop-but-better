//! Jump list sources (`docs/dock-extras.md` 3.2 to 3.5, package JL1).
//!
//! What this module gives the dock's jump list worker (JL2), all on the calling thread and with COM already initialised
//! where a function says so:
//!
//! - [`appid`]: the file name hash of an AppID, the implicit AppID of an unpackaged exe, the two file paths of an AppID
//!   and their write times.
//! - [`destlist`] and [`custom`]: strict, read-only parsers of the two undocumented containers. A failed format check
//!   drops that section; nothing here guesses.
//! - [`read`]: the documented lists (Recent, Frequent), removal of one recent item, the pinned items of the compound
//!   file and the sections of the custom file, as [`Destination`]s.
//!
//! Nothing here writes a jump list file. The one write is `IApplicationDestinations::RemoveDestination` ([`read::remove`]).
//! No path or item name is logged.

pub mod appid;
pub mod custom;
pub mod destlist;
pub mod read;

use std::fmt;

/// A known category of the documented API: `ADLT_RECENT` or `ADLT_FREQUENT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Known {
    Recent,
    Frequent,
}

/// One entry of a jump list, as the documented API, a pinned link or a custom file link gives it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Destination {
    /// What the row shows: the display name of the item, or the link's title (indirect strings resolved).
    pub label: String,
    /// The item's parsing name (`SIGDN_DESKTOPABSOLUTEPARSING`: the file path for a file, `shell:...` or `::{...}` for a
    /// shell object), or the link's target path when it has no ID list. Empty when the entry has none.
    pub parsing_name: String,
    /// The type for the row icon, lower case with the leading dot (`.docx`); `None` for a folder or no extension. Taken
    /// from the name only: no file is opened.
    pub ext: Option<String>,
    /// The item is a folder (the shell item's `SFGAO_FOLDER`).
    pub folder: bool,
    /// A link's arguments (a task). `None` for a plain item.
    pub args: Option<String>,
    /// A link's working directory.
    pub dir: Option<String>,
    /// A link's `System.AppUserModel.ID` (a packaged app's task).
    pub aumid: Option<String>,
}

/// Why a read failed. The text never holds a path or an item name.
#[derive(Debug)]
pub enum Error {
    /// A COM or file call failed.
    Win(windows::core::Error),
    /// A file is too large (past the cap) or not a compound file.
    File(&'static str),
    /// A container failed its format check.
    Destlist(destlist::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Win(e) => write!(f, "{e}"),
            Self::File(why) => f.write_str(why),
            Self::Destlist(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<windows::core::Error> for Error {
    fn from(e: windows::core::Error) -> Self {
        Self::Win(e)
    }
}

impl From<destlist::Error> for Error {
    fn from(e: destlist::Error) -> Self {
        Self::Destlist(e)
    }
}

/// The lower case extension of `name` with its leading dot, from the last path component only. `None` for no extension
/// (a folder name, `.hidden`), a trailing dot, or text that is not a name (a `shell:` or `::{` object).
pub fn ext_of(name: &str) -> Option<String> {
    if name.starts_with("::{") || name.starts_with("shell:") || name.ends_with(['\\', '/']) {
        return None;
    }
    let last = name.rsplit(['\\', '/']).next()?;
    let dot = last.rfind('.')?;
    let ext = &last[dot..];
    (dot > 0 && ext.len() > 1).then(|| ext.to_lowercase())
}

#[cfg(test)]
mod tests;
