//! The model of the Presets page (`docs/settings-presets.md` 2.9 to 2.11): the list (built-ins, then the files of the
//! presets folder), what each entry allows, "In use", the one-level undo, the name field, the replace question and the
//! preview of a paste. Pure: the window draws it (`ui/presets.rs`) and carries out its actions (`app/presets.rs`).

mod ops;
mod preview;

use std::path::PathBuf;

use dbb_config::preset::{self, builtin, folder::Listed, Imported, Preset};
use dbb_config::Settings;

pub use ops::{
    apply_to_file, copy_message, replace_question, run_folder, undo_in_file, Applied, PresetAction,
    LONG_STRING_CHARS,
};
pub use preview::{label_of, value_text, ChangeRow, Preview, MAX_NOTES, SCROLL_AFTER};

/// What an entry of the list is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Read-only, always listed first.
    BuiltIn,
    /// A preset file of the folder.
    File,
    /// A file that is not a preset: listed greyed with its error.
    Broken,
}

/// The buttons an entry has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Allowed {
    pub apply: bool,
    pub copy: bool,
    pub rename: bool,
    pub delete: bool,
}

/// One line of the list.
#[derive(Clone, Debug)]
pub struct Entry {
    pub kind: Kind,
    /// The preset's name, or the file name of a file that is not a preset.
    pub name: String,
    /// The file (not for a built-in).
    pub path: Option<PathBuf>,
    /// The preset (not for a broken file).
    pub preset: Option<Preset>,
    /// The grey text: how far the preset is from the default, or why the file is not one.
    pub summary: String,
    /// Applying it would change nothing.
    pub in_use: bool,
}

impl Entry {
    fn builtin(p: Preset, current: &Settings) -> Self {
        let summary = if preset::matches(&dbb_config::release_defaults(), &p) {
            "Resets the look".to_string()
        } else {
            changes_from_default(&dbb_config::release_defaults(), &p)
        };
        Self::of(Kind::BuiltIn, None, p, summary, current)
    }

    fn of(
        kind: Kind,
        path: Option<PathBuf>,
        p: Preset,
        summary: String,
        current: &Settings,
    ) -> Self {
        Self {
            kind,
            name: p.name.clone(),
            path,
            in_use: preset::matches(current, &p),
            preset: Some(p),
            summary,
        }
    }

    fn listed(l: Listed, current: &Settings) -> Self {
        match l.item {
            Ok(i) => {
                let summary = changes_from_default(&Settings::default(), &i.preset);
                Self::of(Kind::File, Some(l.path), i.preset, summary, current)
            }
            Err(e) => Self {
                kind: Kind::Broken,
                name: l.file_name,
                path: Some(l.path),
                preset: None,
                summary: e.to_string(),
                in_use: false,
            },
        }
    }

    /// Which buttons this entry has: a built-in cannot be renamed or deleted, a broken file only deleted.
    pub fn allowed(&self) -> Allowed {
        let on = self.preset.is_some();
        Allowed {
            apply: on,
            copy: on,
            rename: self.kind == Kind::File,
            delete: self.kind != Kind::BuiltIn,
        }
    }
}

/// "7 changes from default": the keys `p` changes on `base` (the release defaults for a built-in, the code defaults
/// for a saved file).
fn changes_from_default(base: &Settings, p: &Preset) -> String {
    match preset::diff(base, p).len() {
        0 => "No changes from default".to_string(),
        1 => "1 change from default".to_string(),
        n => format!("{n} changes from default"),
    }
}

/// What the page is asking the user for besides the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    Idle,
    /// "Save current…": the name field is open.
    Saving,
    /// The name of this file is a text field.
    Renaming(PathBuf),
    /// "Delete “X”? [Delete] [Keep]" in place of the buttons of this file.
    ConfirmDelete(PathBuf),
}

/// Everything the Presets page remembers between frames.
#[derive(Debug)]
pub struct PresetsState {
    entries: Vec<Entry>,
    pub mode: Mode,
    /// The text of the name field (Save current, Rename).
    pub field: String,
    /// The name field was just opened and takes the keyboard focus once.
    pub focus: bool,
    /// The pasted preset waiting for a choice; it replaces the top of the page.
    pub preview: Option<Preview>,
    /// The look before the last apply (one level).
    undo: Option<Preset>,
    /// The status line of the page: what the last apply did (with Undo while there is one).
    pub note: Option<String>,
    /// The action that found its name taken, waiting for "Replace?".
    replace: Option<PresetAction>,
    /// The settings the "In use" marks were computed for.
    seen: Option<Settings>,
}

impl Default for PresetsState {
    fn default() -> Self {
        Self::new()
    }
}

impl PresetsState {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            mode: Mode::Idle,
            field: String::new(),
            focus: false,
            preview: None,
            undo: None,
            note: None,
            replace: None,
            seen: None,
        }
    }

    /// The list, built-ins first, then the files by name.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn builtins(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|e| e.kind == Kind::BuiltIn)
    }

    pub fn files(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|e| e.kind != Kind::BuiltIn)
    }

    /// The list after reading the folder (`listed` comes sorted from `folder::list`).
    pub fn set_list(&mut self, listed: Vec<Listed>, current: &Settings) {
        self.entries = builtin::all()
            .into_iter()
            .map(|p| Entry::builtin(p, current))
            .chain(listed.into_iter().map(|l| Entry::listed(l, current)))
            .collect();
        self.seen = Some(current.clone());
        if let Some(p) = self.preview.as_mut() {
            p.refresh(current);
        }
    }

    /// Recomputes "In use" and the preview when the settings are not the ones last seen. A no-op otherwise, so a frame
    /// costs nothing.
    pub fn sync(&mut self, current: &Settings) {
        if self.seen.as_ref() == Some(current) {
            return;
        }
        for e in &mut self.entries {
            e.in_use = e
                .preset
                .as_ref()
                .is_some_and(|p| preset::matches(current, p));
        }
        if let Some(p) = self.preview.as_mut() {
            p.refresh(current);
        }
        self.seen = Some(current.clone());
    }

    /// An apply went through: remember how to undo it.
    pub fn applied(&mut self, name: &str, undo: Preset) {
        self.undo = Some(undo);
        self.note = Some(format!("Applied \u{201c}{name}\u{201d}."));
        self.close_asking();
    }

    /// The undo to run, if there is one.
    pub fn undo(&self) -> Option<&Preset> {
        self.undo.as_ref()
    }

    /// The undo ran (or failed for good): it is gone.
    pub fn undone(&mut self, ok: bool) {
        self.undo = None;
        self.note = ok.then(|| "Undone.".to_string());
    }

    /// The user changed `key` in the window: a preset key drops the undo (it would undo more than the apply), any other
    /// key (`dock.pinned`) leaves it.
    pub fn note_change(&mut self, key: &str) {
        if self.undo.is_some() && preset::is_preset_key(key) {
            self.undo = None;
            self.note = None;
        }
    }

    /// The window closes the name field, the delete question and the replace question (not the preview).
    pub fn close_asking(&mut self) {
        self.mode = Mode::Idle;
        self.field.clear();
        self.focus = false;
        self.replace = None;
    }

    pub fn begin_save(&mut self) {
        self.close_asking();
        self.mode = Mode::Saving;
        self.focus = true;
    }

    pub fn begin_rename(&mut self, entry: &Entry) {
        self.close_asking();
        if let (Kind::File, Some(path)) = (entry.kind, entry.path.clone()) {
            self.field = entry.name.clone();
            self.mode = Mode::Renaming(path);
            self.focus = true;
        }
    }

    pub fn begin_delete(&mut self, entry: &Entry) {
        self.close_asking();
        if let Some(path) = entry.path.clone().filter(|_| entry.allowed().delete) {
            self.mode = Mode::ConfirmDelete(path);
        }
    }

    /// A folder action found its name taken: ask "Replace “X”?".
    pub fn ask_replace(&mut self, action: PresetAction) {
        self.replace = Some(action);
    }

    /// The question to show, if one is open.
    pub fn replace_question(&self) -> Option<String> {
        self.replace
            .as_ref()
            .and_then(PresetAction::target_name)
            .map(|n| replace_question(&n))
    }

    /// "Replace": the action to run again, now allowed to write over the other preset.
    pub fn confirm_replace(&mut self) -> Option<PresetAction> {
        self.replace.take().map(PresetAction::with_replace)
    }

    pub fn cancel_replace(&mut self) {
        self.replace = None;
    }

    /// Shows the preview of a pasted preset.
    pub fn open_preview(&mut self, imported: Imported, current: &Settings) {
        self.close_asking();
        self.preview = Some(Preview::new(imported, current));
    }

    pub fn close_preview(&mut self) {
        self.preview = None;
        self.replace = None;
    }
}

#[cfg(test)]
mod tests;
