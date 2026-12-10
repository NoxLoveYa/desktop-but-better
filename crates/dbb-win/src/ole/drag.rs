//! The drag source: a shell drag of files of one folder (`docs/dock-extras.md` 4.5).

use std::{
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::HWND,
        System::{
            Com::{IBindCtx, IDataObject},
            Ole::{DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE},
        },
        UI::Shell::{
            Common::ITEMIDLIST, ILClone, ILFindLastID, ILFree, ILRemoveLastID, SHCreateDataObject,
            SHDoDragDrop, SHParseDisplayName,
        },
    },
};

use super::DropEffect;

/// Starts a shell drag of `paths` (files of one folder) with the shell's own drag image, and returns the effect the
/// target chose. Blocks in OLE's loop until the drop: call it from a posted message's handler with no `RefCell` of
/// the app borrowed (our own drop target's callbacks run inside it).
pub fn drag_paths(owner: HWND, paths: &[PathBuf]) -> Result<DropEffect, String> {
    let data = data_object_for(paths)?;
    // Move stays allowed: a drag to a folder on the same drive moves the file (hand check 8); the target picks.
    let allowed = DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0 | DROPEFFECT_LINK.0);
    // SAFETY: `owner` is a window of this thread; `None` for the source selects the shell's default drop source.
    let effect = unsafe { SHDoDragDrop(Some(owner), &data, None, allowed) }
        .map_err(|e| format!("SHDoDragDrop failed: {e}"))?;
    Ok(DropEffect::from_raw(effect.0))
}

/// The common folder of the paths; an error for an empty list, a path with no folder, or files of several folders.
pub(super) fn common_parent(paths: &[PathBuf]) -> Result<&Path, String> {
    let first = paths.first().ok_or("nothing to drag")?;
    let parent = first
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or("the path has no folder")?;
    if paths.iter().any(|p| p.parent() != Some(parent)) {
        return Err("the files are not in one folder".to_string());
    }
    Ok(parent)
}

/// An absolute item ID list the shell allocated; freed on drop.
struct Pidl(*mut ITEMIDLIST);

impl Pidl {
    fn parse(path: &Path) -> Result<Self, String> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut pidl = std::ptr::null_mut();
        // SAFETY: `wide` is NUL-terminated and outlives the call; the shell allocates `pidl`, freed in `Drop`.
        unsafe { SHParseDisplayName(PCWSTR(wide.as_ptr()), None::<&IBindCtx>, &mut pidl, 0, None) }
            .map_err(|e| format!("cannot find an item for a path: {e}"))?;
        Ok(Self(pidl))
    }
}

impl Drop for Pidl {
    fn drop(&mut self) {
        // SAFETY: the list was allocated by the shell (or `ILClone`) and is freed once.
        unsafe { ILFree(Some(self.0)) };
    }
}

/// The shell data object of files of one folder: the parent folder's ID list plus the children's.
pub(crate) fn data_object_for(paths: &[PathBuf]) -> Result<IDataObject, String> {
    common_parent(paths)?;
    let items = paths
        .iter()
        .map(|p| Pidl::parse(p))
        .collect::<Result<Vec<_>, _>>()?;
    // SAFETY: every list is valid until `items` drops at the end of this function; the child pointers point into
    // them and the parent is a clone with its last id removed.
    unsafe {
        let parent = Pidl(ILClone(items[0].0));
        if parent.0.is_null() || !ILRemoveLastID(Some(parent.0)).as_bool() {
            return Err("a path has no parent folder item".to_string());
        }
        let children: Vec<*const ITEMIDLIST> = items
            .iter()
            .map(|p| ILFindLastID(p.0) as *const ITEMIDLIST)
            .collect();
        SHCreateDataObject::<_, IDataObject>(Some(parent.0), Some(&children), None::<&IDataObject>)
            .map_err(|e| format!("SHCreateDataObject failed: {e}"))
    }
}
