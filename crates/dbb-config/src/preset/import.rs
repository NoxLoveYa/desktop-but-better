//! Strict import of a preset (`docs/settings-presets.md` 2.5): the clipboard text or the text of a file in, a `Preset` and
//! a list of notes out. Nothing in a preset can run code or name a file: only the keys of `PRESET_KEYS` get through, and
//! the values go through the same parse as `settings.json`.

use std::fmt;

use serde_json::Value;

use super::keys::{is_local_key, is_preset_key};
use super::tree::{flatten, flatten_limited, set_path, Limit};
use super::{codec, Preset};
use crate::json::is_retired_key;
use crate::{parse, to_value, Settings};

/// The version of the preset format (`"dbb_preset": 1`).
pub const FORMAT_VERSION: i64 = 1;
/// Longest text of a preset file or of the JSON inside a clipboard string.
pub const MAX_JSON_BYTES: usize = 16 * 1024;
/// Longest name, in characters.
pub const MAX_NAME_CHARS: usize = 64;
/// Deepest key of `settings` that is read: a section and a key, with room for a sub-object.
const MAX_DEPTH: usize = 4;
/// Most values in `settings`.
const MAX_LEAVES: usize = 200;

/// Why a text is not a preset at all. `Display` is a sentence for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportError {
    /// The text has no `dbb-preset-1-` in it.
    NoPreset,
    /// A newer format: `dbb-preset-2-`, or `"dbb_preset": 2`.
    NewerVersion,
    /// More text than the caps allow.
    TooLarge,
    /// The payload is not base32 or not JSON.
    Damaged,
    /// JSON, but not a preset; the text says what is wrong.
    NotPreset(String),
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoPreset => f.write_str("The clipboard holds no dbb preset."),
            Self::NewerVersion => f.write_str("This preset was made by a newer dbb."),
            Self::TooLarge => f.write_str("That text is too long to be a preset."),
            Self::Damaged => f.write_str("The preset is damaged; copy it again."),
            Self::NotPreset(why) => write!(f, "Not a dbb preset: {why}."),
        }
    }
}

impl std::error::Error for ImportError {}

/// What kind of change an import made to a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteKind {
    /// The key is not part of presets, or not known: left out.
    Ignored,
    /// A number outside its range: set to the nearest end.
    Clamped,
    /// A wrong type, an unknown choice or a bad text: the key takes its default.
    DefaultUsed,
}

/// One thing an import did not take as it was. `key` is the dotted key (a section name when the section was wrong); the
/// settings window may write its own sentence with the row label. `message` is a complete sentence with the key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub key: String,
    pub kind: NoteKind,
    pub message: String,
}

/// A preset that passed the checks, and what was changed on the way.
#[derive(Clone, Debug, PartialEq)]
pub struct Imported {
    /// The cleaned name (also `preset.name`).
    pub name: String,
    pub preset: Preset,
    pub notes: Vec<Note>,
}

/// Removes control and hidden characters (the bidi controls and the zero-width ones, so a name cannot hide or reorder
/// text in a list), trims, and cuts to `MAX_NAME_CHARS` characters.
pub fn clean_name(raw: &str) -> String {
    let kept: String = raw.chars().filter(|&c| !is_hidden(c)).collect();
    let cut: String = kept.trim().chars().take(MAX_NAME_CHARS).collect();
    cut.trim().to_string()
}

fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{00AD}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

/// A preset from clipboard text (`docs/settings-presets.md` 2.4 and 2.5).
pub fn import(clipboard: &str) -> Result<Imported, ImportError> {
    import_json(&codec::unwrap(clipboard)?)
}

/// A preset from the JSON text of 2.3 (a file, or the inside of a clipboard string).
pub fn import_json(text: &str) -> Result<Imported, ImportError> {
    if text.len() > MAX_JSON_BYTES {
        return Err(ImportError::TooLarge);
    }
    let Ok(Value::Object(root)) = serde_json::from_str::<Value>(text) else {
        return Err(not_preset("not a JSON object"));
    };
    check_version(root.get("dbb_preset"))?;
    let name = match root.get("name") {
        Some(Value::String(s)) => clean_name(s),
        _ => String::new(),
    };
    if name.is_empty() {
        return Err(not_preset("it has no name"));
    }
    let Some(settings) = root.get("settings").filter(|v| v.is_object()) else {
        return Err(not_preset("it has no settings"));
    };
    let mut leaves = Vec::new();
    match flatten_limited(settings, MAX_DEPTH, MAX_LEAVES, &mut leaves) {
        Ok(()) => {}
        Err(Limit::Depth) => return Err(not_preset("the settings are nested too deep")),
        Err(Limit::Leaves) => return Err(not_preset("it has too many settings")),
    }
    let (kept, mut notes) = split_keys(leaves);
    let (settings, warnings) = parse_kept(&kept)?;
    notes.extend(warnings.iter().map(|w| warning_note(w)));
    Ok(Imported {
        name: name.clone(),
        preset: Preset::new(name, settings),
        notes,
    })
}

fn not_preset(why: &str) -> ImportError {
    ImportError::NotPreset(why.to_string())
}

fn check_version(v: Option<&Value>) -> Result<(), ImportError> {
    match v {
        None => Err(not_preset("it has no version")),
        Some(Value::Number(n)) if n.as_i64() == Some(FORMAT_VERSION) => Ok(()),
        Some(Value::Number(n)) if n.as_i64().is_some_and(|v| v > FORMAT_VERSION) => {
            Err(ImportError::NewerVersion)
        }
        Some(_) => Err(not_preset("the version is not 1")),
    }
}

/// The preset keys of `leaves`, and one note for each other key. Retired keys (an older preset's) are dropped without a note.
fn split_keys(leaves: Vec<(String, Value)>) -> (Vec<(String, Value)>, Vec<Note>) {
    let known: Vec<String> = flatten(&to_value(&Settings::default()))
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    let (mut kept, mut notes) = (Vec::new(), Vec::new());
    for (key, value) in leaves {
        if is_preset_key(&key) {
            kept.push((key, value));
            continue;
        }
        if is_retired_key(&key) {
            continue;
        }
        let message = if is_local_key(&key) || known.contains(&key) {
            format!("{key} is not part of presets; ignored.")
        } else {
            format!("{key}: unknown setting; ignored.")
        };
        notes.push(Note {
            key,
            kind: NoteKind::Ignored,
            message,
        });
    }
    (kept, notes)
}

/// The kept keys through the parse of `settings.json`: the same type, range and choice rules.
fn parse_kept(kept: &[(String, Value)]) -> Result<(Settings, Vec<String>), ImportError> {
    let mut tree = Value::Object(serde_json::Map::new());
    for (key, value) in kept {
        set_path(&mut tree, key, value.clone());
    }
    let parsed = parse(&tree.to_string()).map_err(|_| not_preset("the settings are not valid"))?;
    Ok((parsed.settings, parsed.warnings))
}

/// A parse warning (`dock.scale: 9 is outside 0.4..1.5, clamped to 1.5`) as a note.
fn warning_note(warning: &str) -> Note {
    let (key, rest) = warning.split_once(": ").unwrap_or(("", warning));
    if let Some((head, to)) = rest.split_once(", clamped to ") {
        return Note {
            key: key.to_string(),
            kind: NoteKind::Clamped,
            message: format!("{key}: {}; set to {to}.", head.replace("..", "–")),
        };
    }
    let why = rest
        .trim_end_matches(", using the default")
        .trim_end_matches(", using the defaults");
    Note {
        key: key.to_string(),
        kind: NoteKind::DefaultUsed,
        message: format!("{key}: {why}; default used."),
    }
}

#[cfg(test)]
mod tests;
