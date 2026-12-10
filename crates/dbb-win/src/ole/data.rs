//! What a drag data object holds: file system items only (`docs/dock-extras.md` 2.2). Virtual items (a browser's
//! download shelf, `CFSTR_FILEDESCRIPTOR` with no path) are refused.

use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};

use windows::Win32::{
    System::{
        Com::{CoTaskMemFree, IDataObject, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, TYMED_HGLOBAL},
        Ole::{ReleaseStgMedium, CF_HDROP},
        SystemServices::SFGAO_FILESYSTEM,
    },
    UI::Shell::{
        DragQueryFileW, IShellItemArray, SHCreateShellItemArrayFromDataObject, HDROP,
        SIGDN_FILESYSPATH,
    },
};

/// `DragQueryFileW`'s "count the files" index.
const COUNT: u32 = u32::MAX;

fn hdrop_format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

fn item_array(data: &IDataObject) -> Option<IShellItemArray> {
    // SAFETY: plain COM call on a live data object.
    unsafe { SHCreateShellItemArrayFromDataObject::<_, IShellItemArray>(data) }.ok()
}

/// True when the data object holds file system items: a `CF_HDROP` list, else a shell item array whose every item is
/// a file system item. Cheap enough to run once per drag entry.
pub fn has_files(data: &IDataObject) -> bool {
    // SAFETY: `QueryGetData` reads the format description on the stack.
    if unsafe { data.QueryGetData(&hdrop_format()) }.is_ok() {
        return true;
    }
    let Some(array) = item_array(data) else {
        return false;
    };
    // SAFETY: plain COM calls on a live item array and its items.
    unsafe {
        let Ok(count) = array.GetCount() else {
            return false;
        };
        count > 0
            && (0..count).all(|i| {
                array
                    .GetItemAt(i)
                    .and_then(|item| item.GetAttributes(SFGAO_FILESYSTEM))
                    .is_ok_and(|got| got == SFGAO_FILESYSTEM)
            })
    }
}

/// The file system paths of the data object: the `CF_HDROP` list, else the item array's `SIGDN_FILESYSPATH` names.
/// Empty when it holds nothing a file system path can name.
pub fn paths_of(data: &IDataObject) -> Vec<PathBuf> {
    hdrop_paths(data)
        .or_else(|| array_paths(data))
        .unwrap_or_default()
}

fn hdrop_paths(data: &IDataObject) -> Option<Vec<PathBuf>> {
    // SAFETY: `GetData` fills a medium we own; the `HGLOBAL` stays valid until `ReleaseStgMedium` below.
    let mut medium: STGMEDIUM = unsafe { data.GetData(&hdrop_format()) }.ok()?;
    // SAFETY: the format asked for `TYMED_HGLOBAL`, so the union holds the global handle.
    let hdrop = HDROP(unsafe { medium.u.hGlobal }.0);
    let paths = read_hdrop(hdrop);
    // SAFETY: the medium came from `GetData` and is released once.
    unsafe { ReleaseStgMedium(&mut medium) };
    Some(paths)
}

fn read_hdrop(hdrop: HDROP) -> Vec<PathBuf> {
    // SAFETY: `hdrop` is a live `CF_HDROP` global; the buffers are sized from the lengths the call reports.
    unsafe {
        let count = DragQueryFileW(hdrop, COUNT, None);
        (0..count)
            .filter_map(|i| {
                let len = DragQueryFileW(hdrop, i, None) as usize;
                let mut buf = vec![0u16; len + 1];
                let got = DragQueryFileW(hdrop, i, Some(&mut buf)) as usize;
                (got > 0).then(|| PathBuf::from(OsString::from_wide(&buf[..got.min(len)])))
            })
            .collect()
    }
}

fn array_paths(data: &IDataObject) -> Option<Vec<PathBuf>> {
    let array = item_array(data)?;
    // SAFETY: plain COM calls on a live item array; each returned name is shell-allocated and freed once below.
    unsafe {
        let count = array.GetCount().ok()?;
        let mut paths = Vec::with_capacity(count as usize);
        for i in 0..count {
            let name = array
                .GetItemAt(i)
                .ok()?
                .GetDisplayName(SIGDN_FILESYSPATH)
                .ok()?;
            // `PWSTR::to_string` would reject unpaired surrogates; paths may hold them.
            paths.push(PathBuf::from(OsString::from_wide(name.as_wide())));
            CoTaskMemFree(Some(name.0 as *const _));
        }
        Some(paths)
    }
}
