//! The copy of the hook DLL explorer loads.
//!
//! Explorer may keep a hook DLL mapped after `UnhookWindowsHookEx` **[U: when user32 unloads it is not documented]**, and a
//! mapped file cannot be replaced or deleted. So the DLL is never loaded from where it ships (the install folder, `target\`):
//! it is copied to `<settings dir>\hook\dbb_trayhook-<first 16 hex of its SHA-256>.dll` when no identical copy exists, and
//! that copy is the one loaded. A new build has another name; the copies of other builds are deleted best effort (one that
//! explorer still maps fails and is tried again at the next start). From the hash check on, the copy is held open, shared for
//! reading only ([`Verified`]), for as long as the observer lives: dbb's own `LoadLibrary` and explorer's loads (the first
//! hooked message, a follow after explorer restarted) map the file that was checked. Credit: `CREDITS.md`.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

use super::sha256::sha256;

/// The DLL's file name as it ships.
pub const DLL_FILE: &str = "dbb_trayhook.dll";
/// A copy's name starts with this, then 16 hex digits, then `.dll`.
const PREFIX: &str = "dbb_trayhook-";
/// A DLL larger than this is not ours (the real one is about 200 KB).
const MAX_DLL_BYTES: u64 = 4 * 1024 * 1024;

/// `dbb_trayhook-<first 8 bytes of the digest as hex>.dll`.
pub fn file_name(digest: &[u8; 32]) -> String {
    let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("{PREFIX}{hex}.dll")
}

/// Whether `name` is the name of a copy (of any build).
pub fn is_copy_name(name: &str) -> bool {
    name.strip_prefix(PREFIX)
        .and_then(|rest| rest.strip_suffix(".dll"))
        .is_some_and(|hex| hex.len() == 16 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Where the DLL ships: next to the running program.
pub fn shipped_dll() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .map(|e| e.with_file_name(DLL_FILE))
}

/// Where the copies live.
pub fn default_dir() -> Option<PathBuf> {
    dbb_config::settings_dir().map(|d| d.join("hook"))
}

/// Opens `path` for reading, **sharing it for reading only**: while the handle lives nobody can write to the file, replace it
/// or delete it (the loader may still map it: that needs read sharing only).
fn open_held(path: &Path) -> Result<File, String> {
    OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// The bytes of an open DLL (bounded: [`MAX_DLL_BYTES`]).
fn read_held(file: &mut File, path: &Path) -> Result<Vec<u8>, String> {
    let len = file
        .metadata()
        .map_err(|e| format!("{}: {e}", path.display()))?
        .len();
    if len == 0 || len > MAX_DLL_BYTES {
        return Err(format!("{}: {len} bytes is not our DLL", path.display()));
    }
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(MAX_DLL_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(bytes)
}

fn read_dll(path: &Path) -> Result<Vec<u8>, String> {
    read_held(&mut open_held(path)?, path)
}

/// A copy of the DLL whose content was compared with its name and which **cannot change until this is dropped**: the file
/// is held open, shared for reading only (the loader needs no more), so nobody can write to it, replace it or delete it, and
/// what [`HookLib::load`] maps, here or in explorer, is what was hashed. The observer keeps it for its whole life.
///
/// [`HookLib::load`]: super::hook::HookLib::load
pub struct Verified {
    pub path: PathBuf,
    _held: File,
}

/// The temporary name of a write: unique per process, and per write in it (a leftover of a dead process never collides).
pub fn temp_name(digest: &[u8; 32]) -> String {
    static WRITES: AtomicU32 = AtomicU32::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "{}.tmp{}-{}-{nanos:x}",
        file_name(digest),
        std::process::id(),
        WRITES.fetch_add(1, Ordering::Relaxed)
    )
}

/// Opens the copy at `target` and keeps it when its content hashes to `digest`; `None` when there is none or it is not.
fn open_matching(target: &Path, digest: &[u8; 32]) -> Option<File> {
    let mut file = open_held(target).ok()?;
    let bytes = read_held(&mut file, target).ok()?;
    (sha256(&bytes) == *digest).then_some(file)
}

/// The copy of `src` in `dir`, made when there is none that holds the same bytes. The returned file is the one to load: its
/// name is the content's hash, its content was just compared with the hash, and it is held ([`Verified`]). A copy of another
/// content under the same name (a damaged file, a planted one) is replaced; when it cannot be, that is an error, never a load
/// of it.
pub fn ensure(src: &Path, dir: &Path) -> Result<Verified, String> {
    let bytes = read_dll(src)?;
    let digest = sha256(&bytes);
    let target = dir.join(file_name(&digest));
    let held = match open_matching(&target, &digest) {
        Some(file) => file,
        None => {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            // Written beside the target and renamed over it: a reader never sees half a file.
            let temp = dir.join(temp_name(&digest));
            let mut out = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)
                .map_err(|e| format!("{}: {e}", temp.display()))?;
            let written = out.write_all(&bytes).and_then(|()| out.flush());
            drop(out);
            if let Err(e) = written.and_then(|()| std::fs::rename(&temp, &target)) {
                let _ = std::fs::remove_file(&temp);
                return Err(format!("{}: {e}", target.display()));
            }
            open_matching(&target, &digest)
                .ok_or_else(|| format!("{}: changed after it was written", target.display()))?
        }
    };
    remove_other_copies(dir, &target);
    Ok(Verified {
        path: target,
        _held: held,
    })
}

/// Deletes the copies of other builds in `dir` (and leftovers of a write that died); a file explorer still maps stays.
fn remove_other_copies(dir: &Path, keep: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let ours = is_copy_name(&name) || (name.starts_with(PREFIX) && name.contains(".dll.tmp"));
        if ours && path != keep {
            if let Err(e) = std::fs::remove_file(&path) {
                log::debug!("tray observer: old copy {} stays: {e}", path.display());
            }
        }
    }
}
