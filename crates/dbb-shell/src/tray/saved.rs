//! The file of the held icons: `%LOCALAPPDATA%\desktop-but-better\tray-icons.json`, next to `tray-order.json`. It is read once,
//! when the host starts and explorer's tray window exists (`host::restore`), and written (atomically, temp file and rename)
//! a moment after the icons changed (`host::arm_snapshot_save`: one timer, a burst is one write) and when the host ends.
//! Never read or written by tests.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use dbb_win::tray::saved::{SavedIcon, SavedSet, MAX_FILE_BYTES};

use super::model::{Applied, Image};
use super::{arm_order_save, lock, model, MODEL};

const FILE_NAME: &str = "tray-icons.json";

/// Where the file is. Tests never touch the real one.
fn path() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    dbb_config::settings_dir().map(|d| d.join(FILE_NAME))
}

/// The icons the last run saved; none when there is no file, when `LOCALAPPDATA` is not set, or when the file cannot be read or
/// understood (one warning; the next write replaces it).
pub fn load() -> SavedSet {
    path().map_or_else(SavedSet::default, |p| load_from(&p))
}

fn load_from(path: &Path) -> SavedSet {
    read(path).unwrap_or_else(|e| {
        log::warn!("{}: {e}; no icon is put back", path.display());
        SavedSet::default()
    })
}

/// The file's icons. A missing file is an empty list; any other failure is an `Err` with the reason.
fn read(path: &Path) -> Result<SavedSet, String> {
    // The size is asked before the text is read: a huge file is never loaded.
    if let Ok(meta) = std::fs::metadata(path) {
        if meta.len() > MAX_FILE_BYTES {
            return Err(format!("{} bytes: too large", meta.len()));
        }
    }
    match std::fs::read_to_string(path) {
        Ok(text) => SavedSet::from_json(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(SavedSet::default()),
        Err(e) => Err(e.to_string()),
    }
}

/// Writes `text` to the file. `false` when there is nowhere to write or the write failed (logged).
fn save(text: &str) -> bool {
    path().is_some_and(|p| save_to(&p, text))
}

fn save_to(path: &Path, text: &str) -> bool {
    match dbb_config::atomic_write(path, text) {
        Ok(()) => true,
        Err(e) => {
            log::warn!("tray icons: not saved: {e}");
            false
        }
    }
}

/// Writes the saved set when it changed (the host's timer, and the end of the host: `last`, which also writes a picture that
/// changed since the last write). Only plain data is copied under the model's lock; the executable lookups, the pictures, base64
/// and JSON, and the write are made outside it.
pub(crate) fn save_snapshot(last: bool) {
    let draft = lock(&MODEL).take_saved(last);
    if let Some(draft) = draft {
        save(&draft.into_text());
    }
}

/// The icons of the file the host read at its start: they stay in what is written until the restore pass decides each one.
pub(crate) fn carry_pending(icons: &[SavedIcon]) {
    lock(&MODEL).carry(icons);
}

/// The restore pass decided the entry `s` (put back, or never to be): it leaves what is written, which is written again.
pub(crate) fn forget_pending(s: &SavedIcon) {
    let dirty = {
        let mut m = lock(&MODEL);
        m.forget_carried(s);
        m.saved_dirty()
    };
    super::arm_snapshot_save(dirty);
}

/// Whether the icon `s` may be put back: not held now, not deleted by its app lately.
pub(crate) fn can_restore(s: &SavedIcon) -> bool {
    lock(&MODEL).can_restore(s)
}

/// Whether the app deleted the icon `s` lately (what `can_restore` says no to, besides an icon held now).
pub(crate) fn was_deleted(s: &SavedIcon) -> bool {
    lock(&MODEL).was_deleted(s)
}

/// Puts the icon `s` back with its picture (the host's restore pass, after the checks).
pub(crate) fn restore_icon(s: &SavedIcon, image: Option<Arc<Image>>) -> Applied {
    let (applied, order_dirty) = {
        let mut m = model();
        (m.restore(s, image), m.order_dirty())
    };
    arm_order_save(order_dirty);
    super::arm_snapshot_save(true);
    applied
}

#[cfg(test)]
mod tests;
