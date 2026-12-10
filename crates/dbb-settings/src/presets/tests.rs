use super::*;
use dbb_config::preset::{self, folder, ImportError};
use dbb_config::{IndicatorStyle, Pin};
use serde_json::json;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

/// A fresh folder under the system temp dir, removed on drop: `settings.json` and `presets\` live in it.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "dbb-settings-presets-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn presets(&self) -> PathBuf {
        self.0.join("presets")
    }

    fn settings(&self) -> PathBuf {
        self.0.join("settings.json")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn with_icon(px: u32) -> Settings {
    let mut s = Settings::default();
    s.dock.icon_px = px;
    s
}

fn clear_glass() -> Preset {
    builtin::all().remove(1)
}

fn names(state: &PresetsState) -> Vec<&str> {
    state.entries().iter().map(|e| e.name.as_str()).collect()
}

fn state_with_files(scratch: &Scratch, current: &Settings) -> PresetsState {
    let dir = scratch.presets();
    for (name, px) in [("zeta", 50), ("Alpha", 60)] {
        let p = preset::capture(&with_icon(px), name);
        folder::save(&dir, &p, false).unwrap();
    }
    std::fs::write(dir.join("broken.json"), "not json").unwrap();
    let mut state = PresetsState::new();
    state.set_list(folder::list(&dir), current);
    state
}

#[test]
fn the_list_is_built_ins_first_then_the_files_by_name() {
    let scratch = Scratch::new();
    let state = state_with_files(&scratch, &Settings::default());
    assert_eq!(
        names(&state),
        [
            "Default",
            "Clear glass",
            "Minimal",
            "Alpha",
            "broken.json",
            "zeta"
        ]
    );
    assert_eq!(state.builtins().count(), 3);
    assert_eq!(state.files().count(), 3);
}

#[test]
fn an_empty_folder_lists_only_the_built_ins() {
    let mut state = PresetsState::new();
    state.set_list(Vec::new(), &Settings::default());
    assert_eq!(names(&state), ["Default", "Clear glass", "Minimal"]);
    assert_eq!(state.files().count(), 0);
}

#[test]
fn each_kind_of_entry_allows_its_own_buttons() {
    let scratch = Scratch::new();
    let state = state_with_files(&scratch, &Settings::default());
    let allowed = |name: &str| {
        state
            .entries()
            .iter()
            .find(|e| e.name == name)
            .unwrap()
            .allowed()
    };
    let all = |apply, copy, rename, delete| Allowed {
        apply,
        copy,
        rename,
        delete,
    };
    assert_eq!(allowed("Clear glass"), all(true, true, false, false));
    assert_eq!(allowed("Alpha"), all(true, true, true, true));
    assert_eq!(allowed("broken.json"), all(false, false, false, true));
}

#[test]
fn summaries_count_the_changes_from_default() {
    let scratch = Scratch::new();
    let state = state_with_files(&scratch, &Settings::default());
    let summary = |name: &str| {
        state
            .entries()
            .iter()
            .find(|e| e.name == name)
            .unwrap()
            .summary
            .clone()
    };
    assert_eq!(summary("Default"), "Resets the look");
    assert_eq!(summary("Clear glass"), "6 changes from default");
    assert_eq!(summary("Alpha"), "1 change from default");
    assert!(summary("broken.json").starts_with("Not a dbb preset"));
}

#[test]
fn in_use_follows_the_settings() {
    let scratch = Scratch::new();
    let release = dbb_config::release_defaults();
    let mut state = state_with_files(&scratch, &release);
    let in_use = |state: &PresetsState| -> Vec<String> {
        state
            .entries()
            .iter()
            .filter(|e| e.in_use)
            .map(|e| e.name.clone())
            .collect()
    };
    assert_eq!(
        in_use(&state),
        ["Default"],
        "Default is the release defaults"
    );
    state.sync(&Settings::default());
    assert!(
        in_use(&state).is_empty(),
        "the code defaults are not the Default preset"
    );
    let now = preset::apply(&Settings::default(), &clear_glass());
    state.sync(&now);
    assert_eq!(in_use(&state), ["Clear glass"]);
    state.sync(&with_icon(60));
    assert_eq!(in_use(&state), ["Alpha"]);
}

#[test]
fn an_apply_sets_the_undo_and_a_manual_change_of_a_preset_key_clears_it() {
    let mut state = PresetsState::new();
    assert!(state.undo().is_none());
    let before = preset::capture(&Settings::default(), "Before");
    state.applied("Clear glass", before.clone());
    assert_eq!(state.undo(), Some(&before));
    assert_eq!(
        state.note.as_deref(),
        Some("Applied \u{201c}Clear glass\u{201d}.")
    );

    // Pinning an app is not a change of the look: the undo stays.
    state.note_change("dock.pinned");
    assert!(state.undo().is_some());
    state.note_change("start_at_signin");
    assert!(state.undo().is_some());

    state.note_change("dock.icon_px");
    assert!(state.undo().is_none());
    assert!(state.note.is_none());
}

#[test]
fn another_apply_replaces_the_undo_and_undoing_drops_it() {
    let mut state = PresetsState::new();
    state.applied("One", preset::capture(&with_icon(50), "a"));
    let second = preset::capture(&with_icon(60), "b");
    state.applied("Two", second.clone());
    assert_eq!(state.undo(), Some(&second));
    state.undone(true);
    assert!(state.undo().is_none());
    assert_eq!(state.note.as_deref(), Some("Undone."));
}

#[test]
fn the_name_field_modes_open_and_close() {
    let scratch = Scratch::new();
    let mut state = state_with_files(&scratch, &Settings::default());
    let entry = |state: &PresetsState, name: &str| {
        state
            .entries()
            .iter()
            .find(|e| e.name == name)
            .unwrap()
            .clone()
    };
    state.begin_save();
    assert_eq!((state.mode.clone(), state.focus), (Mode::Saving, true));

    let alpha = entry(&state, "Alpha");
    state.begin_rename(&alpha);
    assert_eq!(state.mode, Mode::Renaming(alpha.path.clone().unwrap()));
    assert_eq!(state.field, "Alpha");

    // Built-ins can be neither renamed nor deleted.
    let builtin = entry(&state, "Minimal");
    state.begin_rename(&builtin);
    assert_eq!(state.mode, Mode::Idle);
    state.begin_delete(&builtin);
    assert_eq!(state.mode, Mode::Idle);

    state.begin_delete(&alpha);
    assert_eq!(state.mode, Mode::ConfirmDelete(alpha.path.unwrap()));
    state.close_asking();
    assert_eq!((state.mode.clone(), state.field.as_str()), (Mode::Idle, ""));
}

#[test]
fn a_taken_name_asks_before_it_replaces() {
    let scratch = Scratch::new();
    let dir = scratch.presets();
    let current = with_icon(70);
    let save = |replace| PresetAction::SaveCurrent {
        name: "  Evening ".into(),
        replace,
    };
    let first = run_folder(&dir, &save(false), &current).unwrap();
    assert_eq!(first.unwrap(), "Saved \u{201c}Evening\u{201d}.");

    let again = save(false);
    let taken = run_folder(&dir, &again, &current).unwrap();
    assert!(matches!(taken, Err(folder::FolderError::NameTaken(_))));

    let mut state = PresetsState::new();
    assert_eq!(state.replace_question(), None);
    state.ask_replace(again);
    assert_eq!(
        state.replace_question().as_deref(),
        Some("Replace \u{201c}Evening\u{201d}?")
    );
    let confirmed = state.confirm_replace().unwrap();
    assert_eq!(confirmed, save(true));
    assert_eq!(state.replace_question(), None);

    let replaced = run_folder(&dir, &confirmed, &with_icon(80)).unwrap();
    assert_eq!(replaced.unwrap(), "Saved \u{201c}Evening\u{201d}.");
    let listed = folder::list(&dir);
    assert_eq!(listed.len(), 1);
    assert_eq!(
        listed[0]
            .item
            .as_ref()
            .unwrap()
            .preset
            .settings()
            .dock
            .icon_px,
        80
    );
}

#[test]
fn a_built_in_name_is_refused_and_cancel_drops_the_question() {
    let scratch = Scratch::new();
    let action = PresetAction::SaveCurrent {
        name: "default".into(),
        replace: false,
    };
    let result = run_folder(&scratch.presets(), &action, &Settings::default()).unwrap();
    assert!(matches!(result, Err(folder::FolderError::Reserved)));
    let mut state = PresetsState::new();
    state.ask_replace(action);
    state.cancel_replace();
    assert!(state.confirm_replace().is_none());
}

#[test]
fn rename_and_delete_work_in_a_folder() {
    let scratch = Scratch::new();
    let dir = scratch.presets();
    let save = PresetAction::SaveCurrent {
        name: "Evening".into(),
        replace: false,
    };
    run_folder(&dir, &save, &with_icon(70)).unwrap().unwrap();
    let file = folder::list(&dir)[0].path.clone();

    let rename = PresetAction::Rename {
        file: file.clone(),
        name: "Night".into(),
        replace: false,
    };
    let said = run_folder(&dir, &rename, &Settings::default()).unwrap();
    assert_eq!(said.unwrap(), "Renamed to \u{201c}Night\u{201d}.");
    assert_eq!(folder::list(&dir)[0].display_name(), "Night");

    let delete = PresetAction::Delete {
        file,
        name: "Night".into(),
    };
    let said = run_folder(&dir, &delete, &Settings::default()).unwrap();
    assert_eq!(said.unwrap(), "Deleted \u{201c}Night\u{201d}.");
    assert!(folder::list(&dir).is_empty());
}

#[test]
fn actions_that_are_not_about_the_folder_are_left_alone() {
    let dir = Path::new("nowhere");
    for a in [
        PresetAction::Paste,
        PresetAction::CopyCurrent,
        PresetAction::Undo,
    ] {
        assert!(run_folder(dir, &a, &Settings::default()).is_none());
    }
}

#[test]
fn apply_writes_one_change_keeps_the_rest_and_undo_puts_the_look_back() {
    let scratch = Scratch::new();
    let path = scratch.settings();
    let mut start = with_icon(66);
    start.dock.pinned = vec![Pin {
        path: Some("C:\\Tools\\Calc.exe".into()),
        ..Pin::default()
    }];
    start.start_at_signin = true;
    dbb_config::update(&path, |s| *s = start.clone()).unwrap();

    let done = apply_to_file(&path, &clear_glass()).unwrap();
    assert_eq!(done.settings.dock.indicator_style, IndicatorStyle::Dot);
    // The look is the preset's, the rest is as it was: icon size (a preset key, absent from the preset) is the release default.
    assert_eq!(
        done.settings.dock.icon_px,
        dbb_config::release_defaults().dock.icon_px
    );
    assert_eq!(done.settings.dock.pinned, start.dock.pinned);
    assert!(done.settings.start_at_signin);
    assert_eq!(dbb_config::load(&path).unwrap().settings, done.settings);
    assert!(path.with_extension("json.bak").is_file());

    let back = undo_in_file(&path, &done.undo).unwrap();
    assert_eq!(back, start);
    assert_eq!(dbb_config::load(&path).unwrap().settings, start);
}

#[test]
fn apply_to_a_broken_settings_file_fails_and_leaves_it_alone() {
    let scratch = Scratch::new();
    let path = scratch.settings();
    std::fs::write(&path, "[1, 2").unwrap();
    assert!(apply_to_file(&path, &clear_glass()).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[1, 2");
}

#[test]
fn the_copy_message_warns_over_two_thousand_characters() {
    let short = "x".repeat(345);
    assert_eq!(
        copy_message("Clear glass", &short),
        "Copied \u{201c}Clear glass\u{201d} (345 characters)."
    );
    let at_limit = "x".repeat(LONG_STRING_CHARS);
    assert!(!copy_message("A", &at_limit).contains("Long"));
    let over = "x".repeat(LONG_STRING_CHARS + 1);
    let msg = copy_message("A", &over);
    assert!(msg.starts_with("Copied \u{201c}A\u{201d} (2001 characters)."));
    assert!(msg.ends_with("Long: some chat apps limit a message to 2,000 characters."));
}

fn pasted(text_settings: serde_json::Value) -> Imported {
    let text = json!({ "dbb_preset": 1, "name": "Pasted", "settings": text_settings }).to_string();
    preset::import_json(&text).unwrap()
}

#[test]
fn the_labels_and_values_come_from_the_row_table() {
    assert_eq!(
        label_of("glass.appearance"),
        "Appearance \u{203a} Glass \u{203a} Frosting"
    );
    assert_eq!(
        label_of("dock.indicator_style"),
        "Dock \u{203a} Indicators \u{203a} Style"
    );
    // No row: the dotted key.
    assert_eq!(label_of("dock.pinned"), "dock.pinned");

    // A toggle, a slider (decimals and unit), a whole-number slider, a choice, and a key with no row.
    assert_eq!(value_text("top_bar.background", &json!(true)), "On");
    assert_eq!(value_text("top_bar.background", &json!(false)), "Off");
    assert_eq!(value_text("glass.blur", &json!(0.5)), "0.50\u{d7}");
    assert_eq!(value_text("top_bar.background_opacity", &json!(40)), "40 %");
    assert_eq!(value_text("dock.indicator_style", &json!("dot")), "Dot");
    assert_eq!(value_text("dock.indicator_style", &json!("odd")), "odd");
    assert_eq!(value_text("no.such.key", &json!("x")), "x");
    assert_eq!(value_text("no.such.key", &json!(3)), "3");
}

#[test]
fn a_preview_lists_the_changes_with_their_labels() {
    let imported = pasted(json!({
        "glass": { "blur": 0.5 },
        "top_bar": { "background": true },
        "dock": { "indicator_style": "dot" }
    }));
    let prev = Preview::new(imported, &Settings::default());
    assert_eq!(prev.name, "Pasted");
    assert_eq!(prev.summary(), "3 changes");
    assert!(prev.can_apply());
    assert!(!prev.scrolls());
    let find = |label: &str| prev.rows.iter().find(|r| r.label.ends_with(label)).unwrap();
    let toggle = find("Glass background");
    assert_eq!((toggle.from.as_str(), toggle.to.as_str()), ("Off", "On"));
    let slider = find("Blur");
    assert_eq!(
        (slider.from.as_str(), slider.to.as_str()),
        ("1.00\u{d7}", "0.50\u{d7}")
    );
    let choice = find("Style");
    assert_eq!((choice.from.as_str(), choice.to.as_str()), ("Bar", "Dot"));
}

#[test]
fn a_preview_with_no_changes_cannot_be_applied() {
    let prev = Preview::new(pasted(json!({})), &Settings::default());
    assert!(prev.rows.is_empty());
    assert!(!prev.can_apply());
    assert_eq!(prev.summary(), "No changes: this is the look you have.");
    assert!(prev.notes.is_empty());
}

#[test]
fn a_preview_follows_the_settings_and_shows_the_notes() {
    let imported = pasted(json!({ "dock": { "pinned": [], "icon_px": 9999 } }));
    let mut prev = Preview::new(imported, &Settings::default());
    assert_eq!(prev.notes.len(), 2, "{:?}", prev.notes);
    assert!(prev.notes_title().starts_with("Notes (2)"));
    assert!(prev.notes.iter().any(|n| n.contains("dock.pinned")));
    assert_eq!(prev.more_text(), None);
    assert_eq!(prev.rows.len(), 1);
    // The settings change while the preview is open: the list is made again.
    let same = preset::apply(&Settings::default(), &prev.preset);
    prev.refresh(&same);
    assert!(!prev.can_apply());
}

#[test]
fn a_long_change_list_scrolls_and_a_long_note_list_is_cut() {
    let busy = pasted(json!({
        "glass": { "appearance": 0.1, "blur": 0.5, "edge_dark": 0.1, "refraction": 1.3, "opacity": 0.9 },
        "top_bar": { "background": true, "background_opacity": 40, "window_title": false },
        "clock": { "date_format": "none" },
        "dock": {
            "hover_effect": "none", "label": false, "bounce": false,
            "indicator_style": "dot", "icon_px": 40
        }
    }));
    let prev = Preview::new(busy, &Settings::default());
    assert_eq!(prev.rows.len(), 14, "{:?}", prev.rows);
    assert!(prev.scrolls());

    let notes = (0..MAX_NOTES + 7)
        .map(|i| preset::Note {
            key: format!("k{i}"),
            kind: preset::NoteKind::Ignored,
            message: format!("k{i} is not part of presets; ignored."),
        })
        .collect();
    let prev = Preview::new(
        Imported {
            notes,
            ..pasted(json!({}))
        },
        &Settings::default(),
    );
    assert_eq!(prev.notes.len(), MAX_NOTES);
    assert_eq!(prev.more_text().as_deref(), Some("and 7 more"));
    assert_eq!(prev.notes_title(), format!("Notes ({})", MAX_NOTES + 7));
}

#[test]
fn opening_a_preview_closes_the_name_field_and_closing_it_drops_the_question() {
    let mut state = PresetsState::new();
    state.begin_save();
    state.open_preview(pasted(json!({})), &Settings::default());
    assert_eq!(state.mode, Mode::Idle);
    assert!(state.preview.is_some());
    state.ask_replace(PresetAction::SavePreset {
        preset: Box::new(clear_glass()),
        replace: false,
    });
    state.close_preview();
    assert!(state.preview.is_none());
    assert_eq!(state.replace_question(), None);
}

#[test]
fn a_clipboard_error_reads_as_a_sentence() {
    let err = preset::import("hello").unwrap_err();
    assert_eq!(err, ImportError::NoPreset);
    assert_eq!(err.to_string(), "The clipboard holds no dbb preset.");
}
