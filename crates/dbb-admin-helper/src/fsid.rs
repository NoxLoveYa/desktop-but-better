//! File identity: which file a path or a handle is, as the file system says it (volume serial number and file index from
//! `GetFileInformationByHandle`), not as a path spells it. A rename, another case, a `\\?\` prefix, a short name or a
//! hard link do not change it.

use std::{
    fs::{File, OpenOptions},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, RawHandle},
    },
};

use windows::Win32::{
    Foundation::HANDLE,
    Globalization::{CompareStringOrdinal, CSTR_EQUAL},
    Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_READ_ATTRIBUTES,
    },
};

use crate::policy::tidy_path;

/// One file on one volume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileId {
    pub volume: u32,
    pub index: u64,
}

/// The identity of the file behind `handle`.
pub fn id_of_handle(handle: RawHandle) -> Option<FileId> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `info` is a live local the call writes through; the handle is valid for the call.
    unsafe { GetFileInformationByHandle(HANDLE(handle), &mut info) }.ok()?;
    Some(FileId {
        volume: info.dwVolumeSerialNumber,
        index: u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow),
    })
}

/// The file (or folder) at `path`, opened for its attributes only, with every share mode so the open disturbs nobody.
pub fn open_for_attributes(path: &str) -> Option<File> {
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode(7)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
        .ok()
}

/// The identity of the file (or folder) at `path`.
pub fn id_of_path(path: &str) -> Option<FileId> {
    id_of_handle(open_for_attributes(path)?.as_raw_handle())
}

/// Whether two paths are the same text for the file system: separators unified, a `\\?\` prefix and a trailing separator
/// gone, and the case compared the way NTFS does (`CompareStringOrdinal`, ignoring case).
pub fn same_path_text(a: &str, b: &str) -> bool {
    let (a, b) = (tidy_path(a), tidy_path(b));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let (wa, wb): (Vec<u16>, Vec<u16>) = (a.encode_utf16().collect(), b.encode_utf16().collect());
    // SAFETY: plain call on two live slices.
    unsafe { CompareStringOrdinal(&wa, &wb, true) == CSTR_EQUAL }
}

/// Whether `a` and `b` are the same file: by identity when both can be opened, by [`same_path_text`] when one cannot
/// (the other program may be gone, or refuse even an attribute read).
pub fn same_image(a: &str, b: &str) -> bool {
    match (id_of_path(a), id_of_path(b)) {
        (Some(x), Some(y)) => x == y,
        _ => same_path_text(a, b),
    }
}

#[cfg(test)]
mod tests;
