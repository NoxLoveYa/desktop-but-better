//! A stack's folder (`docs/dock-extras.md` 4.2): a known folder is asked of the shell at each open (a moved Downloads folder
//! is followed), a folder of the user's own is its path as written. One registry-backed shell call, no disk wait.

use std::path::PathBuf;

use dbb_config::{KnownFolder, Stack};
use windows::{
    core::GUID,
    Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{
            FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music,
            FOLDERID_Pictures, FOLDERID_Profile, FOLDERID_Videos, SHGetKnownFolderPath,
            KF_FLAG_DEFAULT,
        },
    },
};

/// The shell's id of a known folder.
fn folder_id(folder: KnownFolder) -> &'static GUID {
    match folder {
        KnownFolder::Downloads => &FOLDERID_Downloads,
        KnownFolder::Documents => &FOLDERID_Documents,
        KnownFolder::Desktop => &FOLDERID_Desktop,
        KnownFolder::Pictures => &FOLDERID_Pictures,
        KnownFolder::Music => &FOLDERID_Music,
        KnownFolder::Videos => &FOLDERID_Videos,
        KnownFolder::Home => &FOLDERID_Profile,
    }
}

/// Where the shell has the known folder now; `None` when it has none (a folder redirected to a missing drive).
pub fn known_path(folder: KnownFolder) -> Option<PathBuf> {
    // SAFETY: a plain call with a constant id; the string it returns is copied and freed once.
    unsafe {
        let p = SHGetKnownFolderPath(folder_id(folder), KF_FLAG_DEFAULT, None).ok()?;
        let path = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        path.filter(|s| !s.is_empty()).map(PathBuf::from)
    }
}

/// The folder a stack shows: `known` wins over `path` (as `dock.stacks` says); `None` when the known folder cannot be
/// resolved, or the entry has neither (the settings reader drops those).
pub fn folder_of(stack: &Stack) -> Option<PathBuf> {
    match (stack.known, stack.path.as_deref()) {
        (Some(k), _) => known_path(k),
        (None, Some(p)) => Some(PathBuf::from(p)),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests;
