//! The file of the remembered tray order: `%LOCALAPPDATA%\desktop-but-better\tray-order.json`, next to `settings.json` but
//! not part of it (the settings watch and the presets never see it). Loaded once at the start; written (atomically, temp file
//! and rename) only when a new icon identity came, a moment after it (`host::arm_order_save`).

use std::path::{Path, PathBuf};

use dbb_win::tray::order::{OrderBook, MAX_FILE_BYTES};

const FILE_NAME: &str = "tray-order.json";

/// Where the file is. Tests never touch the real one.
fn path() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    dbb_config::settings_dir().map(|d| d.join(FILE_NAME))
}

/// The order saved by an earlier run; empty when there is none, when `LOCALAPPDATA` is not set, or when the file cannot be
/// read or understood (one warning, then the next write replaces it).
pub fn load() -> OrderBook {
    path().map_or_else(OrderBook::default, |p| load_from(&p))
}

fn load_from(path: &Path) -> OrderBook {
    // The size is asked before the text is read: a huge file is never loaded.
    if let Ok(meta) = std::fs::metadata(path) {
        if meta.len() > MAX_FILE_BYTES {
            log::warn!(
                "{}: {} bytes, too large; the tray order starts empty",
                path.display(),
                meta.len()
            );
            return OrderBook::default();
        }
    }
    match std::fs::read_to_string(path) {
        Ok(text) => OrderBook::from_json(&text).unwrap_or_else(|e| {
            log::warn!("{}: {e}; the tray order starts empty", path.display());
            OrderBook::default()
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => OrderBook::default(),
        Err(e) => {
            log::warn!("{}: {e}; the tray order starts empty", path.display());
            OrderBook::default()
        }
    }
}

/// Writes `text` to the order file. `false` when there is nowhere to write or the write failed (logged).
pub fn save(text: &str) -> bool {
    path().is_some_and(|p| save_to(&p, text))
}

fn save_to(path: &Path, text: &str) -> bool {
    match dbb_config::atomic_write(path, text) {
        Ok(()) => true,
        Err(e) => {
            log::warn!("tray order: not saved: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests;
