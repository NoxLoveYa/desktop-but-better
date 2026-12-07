//! The copy of the hook DLL explorer loads.
//!
//! Explorer may keep a hook DLL mapped after `UnhookWindowsHookEx` **[U: when user32 unloads it is not documented]**, and a
//! mapped file cannot be replaced or deleted. So the DLL is never loaded from where it ships (the install folder, `target\`):
//! it is copied to `<settings dir>\hook\dbb_trayhook-<first 16 hex of its SHA-256>.dll` when no identical copy exists, and
//! that copy is the one loaded. A new build has another name; the copies of other builds are deleted best effort (one that
//! explorer still maps fails and is tried again at the next start). Credit: `CREDITS.md`.

use std::path::{Path, PathBuf};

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

fn read_dll(path: &Path) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.len() == 0 || meta.len() > MAX_DLL_BYTES {
        return Err(format!(
            "{}: {} bytes is not our DLL",
            path.display(),
            meta.len()
        ));
    }
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The copy of `src` in `dir`, made when there is none that holds the same bytes. The returned file is the one to load: its
/// name is the content's hash and its content was just compared with the hash. A copy of another content under the same name
/// (a damaged file, a planted one) is replaced; when it cannot be, that is an error, never a load of it.
pub fn ensure(src: &Path, dir: &Path) -> Result<PathBuf, String> {
    let bytes = read_dll(src)?;
    let digest = sha256(&bytes);
    let target = dir.join(file_name(&digest));
    let current = read_dll(&target)
        .ok()
        .is_some_and(|existing| sha256(&existing) == digest);
    if !current {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        // Written beside the target and renamed over it: a reader never sees half a file.
        let temp = dir.join(format!("{}.tmp{}", file_name(&digest), std::process::id()));
        std::fs::write(&temp, &bytes).map_err(|e| format!("{}: {e}", temp.display()))?;
        if let Err(e) = std::fs::rename(&temp, &target) {
            let _ = std::fs::remove_file(&temp);
            return Err(format!("{}: {e}", target.display()));
        }
    }
    remove_other_copies(dir, &target);
    Ok(target)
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
