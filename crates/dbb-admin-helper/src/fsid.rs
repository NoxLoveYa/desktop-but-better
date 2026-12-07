//! File identity: which file a path or a handle is, as the file system says it (the 128-bit file ID and the 64-bit volume
//! serial number from `GetFileInformationByHandleEx(FileIdInfo)`, the 64-bit index and 32-bit serial of
//! `GetFileInformationByHandle` only where the file system has no `FileIdInfo`), not as a path spells it. A rename,
//! another case, a `\\?\` prefix, a short name or a hard link do not change it.
//!
//! Every open of a path the user controls goes through [`open_for_attributes`] (or the open in `setup::source`) with
//! `SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION`: the helper is elevated, and the open must not hand its token to a
//! server behind that path (a named pipe, a network redirector) that could impersonate it.

use std::{
    ffi::c_void,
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
        FileIdInfo, FileRemoteProtocolInfo, GetFileInformationByHandle,
        GetFileInformationByHandleEx, GetFinalPathNameByHandleW, BY_HANDLE_FILE_INFORMATION,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_ID_INFO, FILE_READ_ATTRIBUTES, FILE_REMOTE_PROTOCOL_INFO,
        GETFINALPATHNAMEBYHANDLE_FLAGS, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
        VOLUME_NAME_DOS,
    },
};

use crate::policy::tidy_path;

/// The flags every elevated open of a user-controlled path carries: backup semantics (folders open too) and an
/// identification-level security quality of service, so the open never lets a server impersonate the helper.
pub const SAFE_OPEN_FLAGS: u32 =
    FILE_FLAG_BACKUP_SEMANTICS.0 | SECURITY_SQOS_PRESENT.0 | SECURITY_IDENTIFICATION.0;

/// One file on one volume. The 64-bit forms are widened; an id read the 64-bit way never equals one read the 128-bit way,
/// which only ever makes two files look different (never the same).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileId {
    pub volume: u64,
    pub index: u128,
}

/// The identity of the file behind `handle`.
pub fn id_of_handle(handle: RawHandle) -> Option<FileId> {
    id_wide(handle).or_else(|| id_narrow(handle))
}

/// `FileIdInfo`: 128-bit file ID and 64-bit volume serial. Fails on file systems that lack it.
fn id_wide(handle: RawHandle) -> Option<FileId> {
    let mut info = FILE_ID_INFO::default();
    // SAFETY: `info` is a live local of exactly the size passed; the handle is valid for the call.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(handle),
            FileIdInfo,
            (&mut info as *mut FILE_ID_INFO).cast::<c_void>(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    }
    .ok()?;
    Some(FileId {
        volume: info.VolumeSerialNumber,
        index: u128::from_le_bytes(info.FileId.Identifier),
    })
}

/// The 64-bit form, for a file system without `FileIdInfo`.
fn id_narrow(handle: RawHandle) -> Option<FileId> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `info` is a live local the call writes through; the handle is valid for the call.
    unsafe { GetFileInformationByHandle(HANDLE(handle), &mut info) }.ok()?;
    Some(FileId {
        volume: u64::from(info.dwVolumeSerialNumber),
        index: u128::from(u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow)),
    })
}

/// The file (or folder) at `path`, opened for its attributes only, with every share mode so the open disturbs nobody.
pub fn open_for_attributes(path: &str) -> Option<File> {
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode(7)
        .custom_flags(SAFE_OPEN_FLAGS)
        .open(path)
        .ok()
}

/// The name of the file behind `file` in the form `flags` asks for.
pub fn final_path(file: &File, flags: GETFINALPATHNAMEBYHANDLE_FLAGS) -> Option<String> {
    let mut buf = vec![0u16; 4096];
    // SAFETY: the handle is valid while `file` lives; `buf` is a live buffer.
    let n = unsafe { GetFinalPathNameByHandleW(HANDLE(file.as_raw_handle()), &mut buf, flags) }
        as usize;
    (n > 0 && n < buf.len()).then(|| String::from_utf16_lossy(&buf[..n]))
}

/// Whether the file behind `file` is on a remote file system: `FileRemoteProtocolInfo` succeeds only for those, and a
/// local file fails it (with `ERROR_NOACCESS` on NTFS, measured; the error differs between file systems, so any failure
/// reads as local). The device name test (`setup::source::is_network_device`) is the other half of the refusal.
pub fn is_remote(file: &File) -> bool {
    let mut info = FILE_REMOTE_PROTOCOL_INFO::default();
    // SAFETY: `info` is a live local of exactly the size passed; the handle is valid while `file` lives.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileRemoteProtocolInfo,
            (&mut info as *mut FILE_REMOTE_PROTOCOL_INFO).cast::<c_void>(),
            size_of::<FILE_REMOTE_PROTOCOL_INFO>() as u32,
        )
    }
    .is_ok()
}

/// The canonical form (`\\?\C:\...`, links followed, case as stored) of the file or folder at `path`, read from a handle
/// opened with [`open_for_attributes`]. `None` when it cannot be opened.
pub fn canonical_path(path: &str) -> Option<String> {
    final_path(&open_for_attributes(path)?, VOLUME_NAME_DOS)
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
