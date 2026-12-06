//! What the Presets page asked for, carried out (`docs/settings-presets.md` 2.9): apply and undo through `settings.json`,
//! the clipboard, and the preset files.

use std::path::PathBuf;

use dbb_config::preset::{self, folder::FolderError, Preset};
use dbb_settings::presets::{self as model, PresetAction};
use dbb_win::window::hwnd_of;

use crate::clipboard;

use super::Running;

impl Running {
    /// `presets\` next to `settings.json`.
    fn presets_dir(&self) -> Option<PathBuf> {
        self.path.as_ref()?.parent().map(|d| d.join("presets"))
    }

    /// Reads the folder: when the page opens and after each write of ours (nobody watches it).
    pub(super) fn reload_presets(&mut self) {
        let listed = self
            .presets_dir()
            .map(|d| preset::folder::list(&d))
            .unwrap_or_default();
        self.ui.presets.set_list(listed, &self.model.settings);
    }

    fn clipboard_owner(&self) -> isize {
        hwnd_of(&*self.window).map_or(0, |h| h.0 as isize)
    }

    pub(super) fn presets_action(&mut self, action: PresetAction) {
        match action {
            PresetAction::Apply(p) => self.apply_preset(&p),
            PresetAction::Undo => self.undo_preset(),
            PresetAction::Paste => self.paste_preset(),
            PresetAction::CopyCurrent => {
                let p = preset::capture(&self.model.settings, "Current settings");
                self.copy_preset(&p);
            }
            PresetAction::Copy(p) => self.copy_preset(&p),
            folder_action => self.folder_action(folder_action),
        }
    }

    /// Flush, copy `settings.json` to `.bak`, keep the undo, one atomic write, show the result.
    fn apply_preset(&mut self, p: &Preset) {
        self.flush();
        let Some(path) = self.path.clone().filter(|_| self.model.queue.is_empty()) else {
            self.set_status(
                "Settings cannot be saved now, so the preset was not applied.",
                true,
            );
            return;
        };
        match model::apply_to_file(&path, p) {
            Ok(done) => {
                self.model.settings = done.settings;
                self.ui.presets.applied(&p.name, done.undo);
                self.ui.presets.close_preview();
                self.clear_error();
                self.apply_look();
            }
            Err(e) => self.set_status(format!("Could not apply “{}”: {e}", p.name), true),
        }
    }

    fn undo_preset(&mut self) {
        self.flush();
        let Some(undo) = self.ui.presets.undo().cloned() else {
            return;
        };
        // As `apply_preset`: the file is written only when nothing of the page waits to be saved.
        let Some(path) = self.path.clone().filter(|_| self.model.queue.is_empty()) else {
            self.set_status(
                "Settings cannot be saved now, so the undo was not made.",
                true,
            );
            return;
        };
        match model::undo_in_file(&path, &undo) {
            Ok(settings) => {
                self.model.settings = settings;
                self.ui.presets.undone(true);
                self.clear_error();
                self.apply_look();
            }
            Err(e) => self.set_status(format!("Could not undo: {e}"), true),
        }
    }

    fn paste_preset(&mut self) {
        let text = match clipboard::get_text(self.clipboard_owner()) {
            Ok(text) => text,
            Err(e) => return self.set_status(e, true),
        };
        match preset::import(&text) {
            Ok(imported) => {
                self.ui.presets.open_preview(imported, &self.model.settings);
                self.clear_error();
            }
            Err(e) => self.set_status(e.to_string(), true),
        }
    }

    fn copy_preset(&mut self, p: &Preset) {
        let text = preset::export(p);
        match clipboard::set_text(self.clipboard_owner(), &text) {
            Ok(()) => self.set_status(model::copy_message(&p.name, &text), false),
            Err(e) => self.set_status(e, true),
        }
    }

    /// Save, rename and delete in the presets folder. A taken name opens "Replace?" and runs again when agreed.
    fn folder_action(&mut self, action: PresetAction) {
        let Some(dir) = self.presets_dir() else {
            self.set_status("The presets folder is not available.", true);
            return;
        };
        match model::run_folder(&dir, &action, &self.model.settings) {
            None => {}
            Some(Ok(message)) => {
                self.ui.presets.close_asking();
                if matches!(action, PresetAction::SavePreset { .. }) {
                    self.ui.presets.close_preview();
                }
                self.reload_presets();
                self.set_status(message, false);
            }
            Some(Err(FolderError::NameTaken(_))) => self.ui.presets.ask_replace(action),
            Some(Err(e)) => self.set_status(e.to_string(), true),
        }
    }
}
