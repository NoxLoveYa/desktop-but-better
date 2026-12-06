//! What the Presets page does with files and text (`docs/settings-presets.md` 2.9): apply and undo through
//! `settings.json`, the folder operations, and the messages for the clipboard. No window, no clipboard.

use std::path::{Path, PathBuf};

use dbb_config::preset::{
    self,
    folder::{self, FolderError},
    Preset,
};
use dbb_config::{Error, Settings};

/// A copied string longer than this gets a warning (Discord limits a message to 2,000 characters).
pub const LONG_STRING_CHARS: usize = 2000;

/// What the Presets page asks for. The window carries it out (`app/presets.rs`).
#[derive(Clone, Debug, PartialEq)]
pub enum PresetAction {
    /// Apply a built-in, a saved preset, or a previewed one.
    Apply(Box<Preset>),
    /// Put back the look from before the last apply.
    Undo,
    /// "Save current…" under a name.
    SaveCurrent {
        name: String,
        replace: bool,
    },
    /// "Save as preset" of the preview.
    SavePreset {
        preset: Box<Preset>,
        replace: bool,
    },
    /// Read the clipboard and show the preview.
    Paste,
    /// "Copy current settings".
    CopyCurrent,
    /// Copy one preset.
    Copy(Box<Preset>),
    Rename {
        file: PathBuf,
        name: String,
        replace: bool,
    },
    Delete {
        file: PathBuf,
        name: String,
    },
}

impl PresetAction {
    /// The name this action wants to give a file: what "Replace “X”?" asks about.
    pub fn target_name(&self) -> Option<String> {
        match self {
            Self::SaveCurrent { name, .. } | Self::Rename { name, .. } => {
                Some(preset::clean_name(name))
            }
            Self::SavePreset { preset, .. } => Some(preset.name.clone()),
            _ => None,
        }
    }

    /// The same action, after the user agreed to replace the preset that has the name.
    pub fn with_replace(mut self) -> Self {
        match &mut self {
            Self::SaveCurrent { replace, .. }
            | Self::SavePreset { replace, .. }
            | Self::Rename { replace, .. } => *replace = true,
            _ => {}
        }
        self
    }
}

/// The result of an apply: the settings as they read back, and the look from before it (the undo).
#[derive(Clone, Debug)]
pub struct Applied {
    pub settings: Settings,
    pub undo: Preset,
}

/// Applies `p` to the file in one atomic write after a copy to `settings.json.bak` (as Reset does). The undo is captured
/// from the file's own settings, read in the same step as the write.
pub fn apply_to_file(path: &Path, p: &Preset) -> Result<Applied, Error> {
    let _ = std::fs::copy(path, path.with_extension("json.bak"));
    let mut before = None;
    let settings = dbb_config::update(path, |s| {
        before = Some(preset::capture(s, "Before"));
        *s = preset::apply(s, p);
    })?;
    let undo = before.unwrap_or_else(|| preset::capture(&settings, "Before"));
    Ok(Applied { settings, undo })
}

/// Puts back the look of an undo: the same write as an apply, with no new undo.
pub fn undo_in_file(path: &Path, undo: &Preset) -> Result<Settings, Error> {
    let _ = std::fs::copy(path, path.with_extension("json.bak"));
    dbb_config::update(path, |s| *s = preset::apply(s, undo))
}

fn quoted(name: &str) -> String {
    format!("\u{201c}{name}\u{201d}")
}

/// Runs a folder action in `dir`. `None` for an action that is not about the folder. The text is the status line.
/// `NameTaken` asks the window to put the "Replace?" question.
pub fn run_folder(
    dir: &Path,
    action: &PresetAction,
    current: &Settings,
) -> Option<Result<String, FolderError>> {
    Some(match action {
        PresetAction::SaveCurrent { name, replace } => {
            let p = preset::capture(current, name);
            folder::save(dir, &p, *replace).map(|_| format!("Saved {}.", quoted(&p.name)))
        }
        PresetAction::SavePreset { preset, replace } => {
            folder::save(dir, preset, *replace).map(|_| format!("Saved {}.", quoted(&preset.name)))
        }
        PresetAction::Rename {
            file,
            name,
            replace,
        } => folder::rename(dir, file, name, *replace)
            .map(|()| format!("Renamed to {}.", quoted(preset::clean_name(name).as_str()))),
        PresetAction::Delete { file, name } => {
            folder::delete(dir, file).map(|()| format!("Deleted {}.", quoted(name)))
        }
        _ => return None,
    })
}

/// The status after a copy to the clipboard, with the warning for a long string.
pub fn copy_message(name: &str, text: &str) -> String {
    let n = text.chars().count();
    let mut msg = format!("Copied {} ({n} characters).", quoted(name));
    if n > LONG_STRING_CHARS {
        msg.push_str(" Long: some chat apps limit a message to 2,000 characters.");
    }
    msg
}

/// The sentence of the replace question.
pub fn replace_question(name: &str) -> String {
    format!("Replace {}?", quoted(name))
}
