//! The release defaults: the settings a fresh install starts with, bundled as `defaults/settings.json`.
//!
//! They are not the code defaults (`Settings::default()`): those stay what a key takes when a user's file does not
//! mention it. The bundled file only holds preferences (no pins, no per-PC records, no start-up flag). It is written as
//! `settings.json` on the first start ([`load_or_seed`]), is what "Reset settings" goes back to, and is what the built-in
//! "Default" preset applies.

use std::path::Path;

use serde_json::{Map, Value};

use crate::{atomic_write, load, parse, Error, Parsed, Settings, FILE_VERSION};

/// The text of `defaults/settings.json`.
pub const RELEASE_DEFAULTS_JSON: &str = include_str!("../defaults/settings.json");

/// The bundled file read over the code defaults.
pub fn release_defaults() -> Settings {
    parse(RELEASE_DEFAULTS_JSON).map_or_else(|_| Settings::default(), |p| p.settings)
}

/// The text written on the first start: the bundled file with the format version first, as every write stamps it.
fn seed_text() -> String {
    let bundled = match serde_json::from_str::<Value>(RELEASE_DEFAULTS_JSON) {
        Ok(Value::Object(o)) => o,
        _ => Map::new(),
    };
    let mut root = Map::new();
    root.insert("version".into(), Value::from(FILE_VERSION));
    root.extend(bundled);
    let mut text = serde_json::to_string_pretty(&root).unwrap_or_default();
    text.push('\n');
    text
}

/// The first start: when `path` does not exist, writes the bundled defaults to it (a failure is logged) and returns
/// `true`. Anything that writes the file at start (the pin sync) must come after this, or the file would hold only that
/// write and the bundled defaults would never be written.
pub fn seed_first_run(path: &Path) -> bool {
    if !matches!(path.try_exists(), Ok(false)) {
        return false;
    }
    match atomic_write(path, &seed_text()) {
        Ok(()) => log::info!(
            "first start: wrote the default settings to {}",
            path.display()
        ),
        Err(e) => log::warn!("first start: default settings not saved: {e}"),
    }
    true
}

/// [`load`] for a start: when the file does not exist ([`seed_first_run`]), the bundled defaults are written to it and
/// returned, even if the write failed. A file that exists is read as [`load`] reads it, so keys it lacks take the code
/// defaults.
pub fn load_or_seed(path: &Path) -> Result<Parsed, Error> {
    if !seed_first_run(path) {
        return load(path);
    }
    Ok(Parsed {
        settings: release_defaults(),
        warnings: Vec::new(),
    })
}

#[cfg(test)]
mod tests;
