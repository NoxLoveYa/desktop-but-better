//! Setting presets (`docs/settings-presets.md` part 2): a named look of the top bar and the dock, saved as a file or
//! copied as text. Pure, like the rest of the crate: no clipboard and no globals; paths come in as arguments.
//!
//! A preset holds only the keys of [`PRESET_KEYS`]. [`apply`] sets every one of them (the preset's value, or the default
//! where it lists nothing) and leaves every other key of the settings alone. The settings window runs the flow around
//! it: flush its edits, copy `settings.json` to `settings.json.bak`, keep `capture(current, ..)` as the one-level undo,
//! then `update(path, |s| *s = preset::apply(s, &p))` for one atomic write.
//!
//! Window API: [`builtin::all`], [`folder::list`] / [`folder::save`] / [`folder::rename`] / [`folder::delete`],
//! [`capture`], [`diff`] and [`matches`] for the preview and the "in use" mark, [`apply`], [`export`] for the clipboard,
//! [`import`] for pasted text and [`import_json`] for a file.

pub mod builtin;
pub mod codec;
pub mod folder;
mod import;
pub mod keys;
mod tree;

use std::collections::HashMap;

use serde_json::{json, Value};

pub use import::{
    clean_name, import, import_json, ImportError, Imported, Note, NoteKind, FORMAT_VERSION,
    MAX_JSON_BYTES, MAX_NAME_CHARS,
};
pub use keys::{is_local_key, is_preset_key, LOCAL_KEYS, PRESET_KEYS};

use crate::{parse, to_value, Settings};
use tree::{flatten, set_path};

/// The name given to a preset saved with a name that is empty after cleaning.
const FALLBACK_NAME: &str = "Preset";

/// A parsed preset: a name and the settings it describes. Keys that are not preset keys hold their defaults.
#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub name: String,
    settings: Settings,
}

impl Preset {
    fn new(name: String, settings: Settings) -> Self {
        Self { name, settings }
    }

    /// The settings of the preset. Only the preset keys mean anything; the rest are defaults.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }
}

/// One key that applying a preset changes: the values as they show in `settings.json`.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// The dotted key, one of [`PRESET_KEYS`].
    pub key: String,
    pub from: Value,
    pub to: Value,
}

/// The preset keys of `from` copied onto `base`; every other key of `base` stays.
fn overlay(base: &Settings, from: &Settings) -> Settings {
    let mut tree = to_value(base);
    let source: HashMap<String, Value> = flatten(&to_value(from)).into_iter().collect();
    for key in PRESET_KEYS {
        if let Some(v) = source.get(*key) {
            set_path(&mut tree, key, v.clone());
        }
    }
    parse(&tree.to_string()).map_or_else(|_| base.clone(), |p| p.settings)
}

/// "Save current": the preset keys of `current` under `name` (cleaned; "Preset" when nothing is left of it).
pub fn capture(current: &Settings, name: &str) -> Preset {
    let mut name = clean_name(name);
    if name.is_empty() {
        name = FALLBACK_NAME.to_string();
    }
    Preset::new(name, overlay(&Settings::default(), current))
}

/// `current` with every preset key set from `p`. Nothing else changes, whatever `p` holds.
pub fn apply(current: &Settings, p: &Preset) -> Settings {
    overlay(current, &p.settings)
}

/// The preset keys that applying `p` to `current` changes, in [`PRESET_KEYS`] order.
pub fn diff(current: &Settings, p: &Preset) -> Vec<Change> {
    let now: HashMap<String, Value> = flatten(&to_value(current)).into_iter().collect();
    let wanted: HashMap<String, Value> = flatten(&to_value(&p.settings)).into_iter().collect();
    PRESET_KEYS
        .iter()
        .filter_map(|key| {
            let (from, to) = (now.get(*key)?, wanted.get(*key)?);
            (from != to).then(|| Change {
                key: (*key).to_string(),
                from: from.clone(),
                to: to.clone(),
            })
        })
        .collect()
}

/// Applying `p` would change nothing: the preset is in use.
pub fn matches(current: &Settings, p: &Preset) -> bool {
    diff(current, p).is_empty()
}

/// The preset as the JSON value of 2.3: only the keys that differ from their default, in the order of `to_value`.
fn to_value_sparse(p: &Preset) -> Value {
    let defaults: HashMap<String, Value> = flatten(&to_value(&Settings::default()))
        .into_iter()
        .collect();
    let mut settings = Value::Object(serde_json::Map::new());
    for (key, value) in flatten(&to_value(&p.settings)) {
        if is_preset_key(&key) && defaults.get(&key) != Some(&value) {
            set_path(&mut settings, &key, value);
        }
    }
    json!({ "dbb_preset": FORMAT_VERSION, "name": p.name, "settings": settings })
}

/// The pretty JSON text of 2.3 with a final newline: the content of a preset file.
pub fn to_json(p: &Preset) -> String {
    let mut text = serde_json::to_string_pretty(&to_value_sparse(p)).unwrap_or_default();
    text.push('\n');
    text
}

/// The clipboard string of 2.4.
pub fn export(p: &Preset) -> String {
    codec::wrap(&to_value_sparse(p).to_string())
}

#[cfg(test)]
mod testdata;
#[cfg(test)]
mod tests;
