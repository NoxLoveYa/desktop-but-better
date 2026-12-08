//! The system places the Start launcher finds by name: Recycle Bin, This PC, Network, Control Panel and the user's
//! folders (Home, Desktop, Documents, Downloads, Pictures, Music, Videos).
//!
//! Each place has a fixed id and English search words; its name comes from the shell
//! (`IShellItem::GetDisplayName(SIGDN_NORMALDISPLAY)`), so it is in the user's language and follows a moved or renamed
//! folder. A folder's path comes from the shell too (`SHGetKnownFolderItem`, `SIGDN_FILESYSPATH`). Reading is a few
//! shell calls, never a window or a launch: [`read`] belongs on a worker thread, not the UI thread.

use windows::core::{GUID, HSTRING};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures,
    FOLDERID_Profile, FOLDERID_Videos, IShellItem, SHCreateItemFromParsingName,
    SHGetKnownFolderItem, KF_FLAG_DEFAULT, SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY,
};

use crate::control_panel::display;

/// One place as the shell names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// A fixed id (`"recycle-bin"`, `"downloads"`), the same on every PC; the launcher's key is `place:<id>`.
    pub id: &'static str,
    /// The shell's name for it, in the user's display language.
    pub name: String,
    /// What opens it, and what the icon is read from: a folder path, `shell:RecycleBinFolder` or a `::{CLSID}` name.
    pub open: String,
    /// A system place (not a folder of the user's).
    pub system: bool,
    /// The English name first, then English search words, so an English search works in any display language.
    pub words: Vec<&'static str>,
}

/// Where a place comes from.
enum Source {
    /// A shell name `SHCreateItemFromParsingName` takes, opened as `open`.
    Shell {
        parsing: &'static str,
        open: &'static str,
    },
    /// A known folder.
    Known(GUID),
}

/// One row of the table: id, English name, extra English words, source.
struct Spec {
    id: &'static str,
    english: &'static str,
    words: &'static [&'static str],
    source: Source,
}

const THIS_PC: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
const NETWORK: &str = "::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}";
const CONTROL_PANEL: &str = "::{26EE0668-A00A-44D7-9371-BEB064C98683}";

/// The places, in the order the shell lists them.
const SPECS: [Spec; 11] = [
    Spec {
        id: "recycle-bin",
        english: "Recycle Bin",
        words: &["trash", "bin", "trash can", "garbage", "deleted files"],
        source: Source::Shell {
            parsing: "::{645FF040-5081-101B-9F08-00AA002F954E}",
            open: "shell:RecycleBinFolder",
        },
    },
    Spec {
        id: "this-pc",
        english: "This PC",
        words: &["my computer", "computer", "drives", "devices and drives"],
        source: Source::Shell {
            parsing: THIS_PC,
            open: THIS_PC,
        },
    },
    Spec {
        id: "network",
        english: "Network",
        words: &["my network", "network places", "network neighborhood"],
        source: Source::Shell {
            parsing: NETWORK,
            open: NETWORK,
        },
    },
    Spec {
        id: "control-panel",
        english: "Control Panel",
        words: &["all control panel items"],
        source: Source::Shell {
            parsing: CONTROL_PANEL,
            open: CONTROL_PANEL,
        },
    },
    Spec {
        id: "home",
        english: "Home",
        words: &["user folder", "profile", "my files", "user profile"],
        source: Source::Known(FOLDERID_Profile),
    },
    Spec {
        id: "desktop",
        english: "Desktop",
        words: &[],
        source: Source::Known(FOLDERID_Desktop),
    },
    Spec {
        id: "documents",
        english: "Documents",
        words: &["my documents", "docs"],
        source: Source::Known(FOLDERID_Documents),
    },
    Spec {
        id: "downloads",
        english: "Downloads",
        words: &["download"],
        source: Source::Known(FOLDERID_Downloads),
    },
    Spec {
        id: "pictures",
        english: "Pictures",
        words: &["photos", "images", "my pictures"],
        source: Source::Known(FOLDERID_Pictures),
    },
    Spec {
        id: "music",
        english: "Music",
        words: &["songs", "audio", "my music"],
        source: Source::Known(FOLDERID_Music),
    },
    Spec {
        id: "videos",
        english: "Videos",
        words: &["movies", "films", "my videos"],
        source: Source::Known(FOLDERID_Videos),
    },
];

/// Reads the places from the shell. Initialises COM for this thread (a single-threaded apartment) and ends it before
/// returning. A place the shell cannot name or find is left out (a folder redirected to a missing drive).
pub fn read() -> Vec<Place> {
    // SAFETY: balanced by `CoUninitialize` below when the call succeeded (`S_OK` or `S_FALSE`); a thread that already
    // has another apartment (`RPC_E_CHANGED_MODE`) still reads fine and must not uninitialise.
    let inited = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    let places = SPECS.iter().filter_map(place_of).collect();
    if inited {
        // SAFETY: balances the successful `CoInitializeEx` above; no COM object of `read` is alive.
        unsafe { CoUninitialize() };
    }
    places
}

fn place_of(spec: &Spec) -> Option<Place> {
    let (item, open) = match &spec.source {
        Source::Shell { parsing, open } => (parse(parsing)?, (*open).to_owned()),
        Source::Known(id) => {
            // SAFETY: a plain call with a constant folder id.
            let item = unsafe { SHGetKnownFolderItem(id, KF_FLAG_DEFAULT, None) }.ok()?;
            let path = display(&item, SIGDN_FILESYSPATH).filter(|p| !p.trim().is_empty())?;
            (item, path)
        }
    };
    let name = display(&item, SIGDN_NORMALDISPLAY)?;
    if name.trim().is_empty() || name.starts_with("::") {
        return None;
    }
    let mut words = vec![spec.english];
    words.extend_from_slice(spec.words);
    Some(Place {
        id: spec.id,
        name,
        open,
        system: matches!(spec.source, Source::Shell { .. }),
        words,
    })
}

fn parse(name: &str) -> Option<IShellItem> {
    // SAFETY: a plain call; the item is released when dropped.
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(name), None) }.ok()
}

#[cfg(test)]
mod tests;
