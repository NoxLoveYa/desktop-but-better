//! The file the elevated install copies: the running helper's own, taken by what the system has mapped, not by a path.
//!
//! `std::env::current_exe` (`GetModuleFileNameW`) keeps returning the path the process started from. That folder is the
//! user's: after the UAC prompt, code of the same user can rename the running file (Windows allows it) and put its own
//! program at the old path, and a copy by path would carry that program into `%ProgramFiles%` and run it elevated.
//! `K32GetMappedFileNameW` on the image base follows the rename and names the file that is really running. This opens that
//! file for reading without `FILE_SHARE_WRITE` and `FILE_SHARE_DELETE`, so from the moment it is open nobody can write,
//! rename or delete it, and checks that the open file is the running one. A file on a network redirector (`\Device\Mup`,
//! ...: [`is_network_device`], and the handle's own answer, [`is_remote`]) is refused first: its server can change it under
//! any lock.
//!
//! 1. the mapped name is read again after the open, and the file at that name is opened for its attributes: its file ID
//!    and volume serial ([`crate::fsid::FileId`]) must equal the open handle's;
//! 2. the name that file reports for itself (`GetFinalPathNameByHandleW`) must equal the open handle's own: a swap between
//!    the first read and the open leaves the two apart.
//!
//! The copy then reads from the handle (see [`Source::copy_to`]). Same-user code that swapped the file *before* the
//! prompt is approved is not stopped by any of this: only a signature check would be.

use std::{
    ffi::c_void,
    fs::{File, OpenOptions},
    io::{self, Seek, SeekFrom},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
};

use windows::{
    core::PCWSTR,
    Win32::{
        Storage::FileSystem::{FILE_SHARE_READ, VOLUME_NAME_DOS, VOLUME_NAME_NT},
        System::{
            LibraryLoader::GetModuleHandleW, ProcessStatus::K32GetMappedFileNameW,
            Threading::GetCurrentProcess,
        },
    },
};

use crate::fsid::{
    final_path, id_of_handle, is_remote, open_for_attributes, same_path_text, SAFE_OPEN_FLAGS,
};

/// A device path as the system names a mapped file (`\Device\HarddiskVolume3\dir\file.exe`) as a path `CreateFileW` opens:
/// the global root of the object namespace, `\\?\GLOBALROOT\Device\...`. `None` for anything else. Pure.
pub fn device_path_to_win32(nt: &str) -> Option<String> {
    (nt.starts_with(r"\Device\") && !nt.chars().any(char::is_control))
        .then(|| format!(r"\\?\GLOBALROOT{nt}"))
}

/// The devices that are network redirectors: a file behind one can be swapped by the server at any time, and its identity
/// and lock mean nothing.
const NETWORK_DEVICES: [&str; 7] = [
    "Mup",
    "LanmanRedirector",
    "WebDavRedirector",
    "MRxDAV",
    "MRxSmb",
    "VBoxMiniRdr",
    "vmhgfs",
];

/// Whether the device path `nt` (`\Device\Mup\server\share\x.exe`) is on a network redirector. The device name is the
/// segment after `\Device\`, compared without regard to case. Pure.
pub fn is_network_device(nt: &str) -> bool {
    let Some(rest) = nt
        .get(..8)
        .filter(|p| p.eq_ignore_ascii_case(r"\Device\"))
        .map(|_| &nt[8..])
    else {
        return false;
    };
    let device = rest.split('\\').next().unwrap_or("");
    NETWORK_DEVICES
        .iter()
        .any(|d| device.eq_ignore_ascii_case(d))
}

/// The running helper, open and checked.
pub struct Source {
    file: File,
    /// The folder the file is in, as `\\?\C:\...`: where `dbb-shell.exe` is looked for.
    pub dir: PathBuf,
}

/// The name (`\Device\...`) of the file mapped as this process's image. Read through `kernel32` (`K32GetMappedFileNameW`),
/// not `psapi.dll`: the exe imports KnownDLLs only (build.rs).
fn mapped_image_name() -> Option<String> {
    let mut buf = vec![0u16; 4096];
    // SAFETY: plain calls; `buf` is a live buffer of the length passed. The module handle of `None` is the image base.
    let n = unsafe {
        let base = GetModuleHandleW(PCWSTR::null()).ok()?;
        K32GetMappedFileNameW(GetCurrentProcess(), base.0 as *const c_void, &mut buf)
    } as usize;
    (n > 0 && n < buf.len()).then(|| String::from_utf16_lossy(&buf[..n]))
}

/// Opens the running helper's own file, locked against write, rename and delete, and proves it is that file. A file on a
/// network location is refused.
pub fn open_running_image() -> Result<Source, String> {
    const NOT_FOUND: &str = "the running helper's file could not be found";
    const NETWORK: &str = "the running helper's file is on a network location";
    let first = mapped_image_name().ok_or(NOT_FOUND)?;
    if is_network_device(&first) {
        return Err(NETWORK.into());
    }
    let path = device_path_to_win32(&first).ok_or(NOT_FOUND)?;
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(SAFE_OPEN_FLAGS)
        .open(&path)
        .map_err(|e| format!("the running helper's file could not be opened: {e}"))?;
    if is_remote(&file) {
        return Err(NETWORK.into());
    }
    // From here the open file cannot be renamed or deleted. Is it still the running one? The mapped name is read again
    // and the file at it opened: it must be this very file (same identity, same name as the handle itself reports; the
    // mapped name may spell a folder in its 8.3 form, so the name is compared after the system expanded it).
    let now = mapped_image_name().ok_or(NOT_FOUND)?;
    let at_name = device_path_to_win32(&now)
        .and_then(|p| open_for_attributes(&p))
        .ok_or(NOT_FOUND)?;
    let id = id_of_handle(file.as_raw_handle()).ok_or(NOT_FOUND)?;
    if id_of_handle(at_name.as_raw_handle()) != Some(id) {
        return Err("the running helper's file is not the file that was opened".into());
    }
    let held = final_path(&file, VOLUME_NAME_NT).ok_or(NOT_FOUND)?;
    if final_path(&at_name, VOLUME_NAME_NT).is_none_or(|n| !same_path_text(&n, &held)) {
        return Err("the running helper's file changed while it was opened".into());
    }
    let dos = final_path(&file, VOLUME_NAME_DOS).ok_or(NOT_FOUND)?;
    let dir = Path::new(&dos).parent().ok_or(NOT_FOUND)?.to_path_buf();
    Ok(Source { file, dir })
}

impl Source {
    /// Writes the file's bytes into `dest` (read from the open handle, never from a path) and returns how many; `dest` is
    /// created new, so an existing file or a planted link there fails the copy.
    pub fn copy_to(&self, dest: &Path) -> io::Result<u64> {
        let expected = self.file.metadata()?.len();
        let mut out = OpenOptions::new().write(true).create_new(true).open(dest)?;
        let mut input = &self.file;
        input.seek(SeekFrom::Start(0))?;
        let copied = io::copy(&mut input, &mut out)?;
        out.sync_all()?;
        if copied != expected {
            return Err(io::Error::other("the copy is not the length of the file"));
        }
        Ok(copied)
    }
}

#[cfg(test)]
mod tests;
