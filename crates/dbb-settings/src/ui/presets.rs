//! The Presets page (`docs/settings-presets.md` 2.11): the buttons, the name field, the preview of a paste and the list of
//! built-in and saved presets. Drawn by hand; the model is `crate::presets`.

use crate::presets::{
    ChangeRow, Entry, Kind, Mode, PresetAction, PresetsState, Preview, SCROLL_AFTER,
};
use dbb_config::preset::MAX_NAME_CHARS;
use egui::{Align, Key, Layout, Margin, RichText, ScrollArea, Ui};

use super::skin::Role;
use super::theme::{self, Palette};
use super::widgets::{action_button, card, card_with, pill_button, row_frame, RowSpec, HINT_SIZE};
use super::{Action, UiState, View};

/// Height of one line of the change list.
const LINE_H: f32 = 22.0;
/// Width of one button of a preset row, with its gap.
const BUTTON_W: f32 = 76.0;
const INTRO: &str = "A preset is the look and behaviour of the top bar and the dock: glass, sizes, items, clock, motion, accent.\nIt never holds your pinned apps, monitors, the glass mode or start-up.";

pub fn show(ui: &mut Ui, state: &mut UiState, view: &View, out: &mut Vec<Action>) {
    let pal = &view.pal;
    let p = &mut state.presets;
    p.sync(view.settings);
    ui.label(
        RichText::new(INTRO)
            .font(theme::regular(12.0))
            .color(pal.weak),
    );
    ui.add_space(10.0);
    match p.preview.take() {
        Some(prev) => {
            if preview_card(ui, pal, &prev, out) {
                p.preview = Some(prev);
            }
        }
        None => toolbar(ui, p, out),
    }
    save_field(ui, pal, p, out);
    questions(ui, pal, p, out);
    lists(ui, pal, p, out);
}

fn toolbar(ui: &mut Ui, p: &mut PresetsState, out: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        if pill_button(ui, true, "Save current\u{2026}").clicked() {
            p.begin_save();
        }
        if pill_button(ui, true, "Paste preset").clicked() {
            out.push(Action::Presets(PresetAction::Paste));
        }
        if pill_button(ui, true, "Copy current settings").clicked() {
            out.push(Action::Presets(PresetAction::CopyCurrent));
        }
    });
    ui.add_space(10.0);
}

/// The text field of a name; `Some(true)` on Enter, `Some(false)` on Esc.
fn name_field(ui: &mut Ui, p: &mut PresetsState, width: f32) -> Option<bool> {
    let edit = egui::TextEdit::singleline(&mut p.field)
        .desired_width(width)
        .hint_text("Name")
        .char_limit(MAX_NAME_CHARS)
        .margin(Margin::symmetric(8, 3));
    let response = ui.add(edit);
    if std::mem::take(&mut p.focus) {
        response.request_focus();
    }
    if response.lost_focus() {
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            return Some(false);
        }
        if ui.input(|i| i.key_pressed(Key::Enter)) {
            return Some(true);
        }
    }
    None
}

/// "Save current…" asks for a name.
fn save_field(ui: &mut Ui, pal: &Palette, p: &mut PresetsState, out: &mut Vec<Action>) {
    if p.mode != Mode::Saving {
        return;
    }
    card(ui, pal, "", |ui| {
        row_frame(ui, pal, true, RowSpec::new("Name", "", 380.0), |ui| {
            let save = |p: &PresetsState, out: &mut Vec<Action>| {
                out.push(Action::Presets(PresetAction::SaveCurrent {
                    name: p.field.clone(),
                    replace: false,
                }));
            };
            // Right to left: Cancel, Save, then the field.
            if pill_button(ui, true, "Cancel").clicked() {
                p.close_asking();
                return;
            }
            if pill_button(ui, true, "Save").clicked() {
                save(p, out);
            }
            match name_field(ui, p, 220.0) {
                Some(true) => save(p, out),
                Some(false) => p.close_asking(),
                None => {}
            }
        });
    });
}

/// The replace question and the status line of the last apply, with Undo.
fn questions(ui: &mut Ui, pal: &Palette, p: &mut PresetsState, out: &mut Vec<Action>) {
    if let Some(q) = p.replace_question() {
        ui.horizontal(|ui| {
            ui.label(RichText::new(q).font(theme::regular(12.5)));
            if pill_button(ui, true, "Replace").clicked() {
                if let Some(a) = p.confirm_replace() {
                    out.push(Action::Presets(a));
                }
            }
            if pill_button(ui, true, "Cancel").clicked() {
                p.cancel_replace();
            }
        });
        ui.add_space(10.0);
    }
    if let Some(note) = p.note.clone() {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(note)
                    .font(theme::regular(12.0))
                    .color(pal.weak),
            );
            if p.undo().is_some() && pill_button(ui, true, "Undo").clicked() {
                out.push(Action::Presets(PresetAction::Undo));
            }
        });
        ui.add_space(10.0);
    }
}

fn lists(ui: &mut Ui, pal: &Palette, p: &mut PresetsState, out: &mut Vec<Action>) {
    let builtins: Vec<Entry> = p.builtins().cloned().collect();
    let files: Vec<Entry> = p.files().cloned().collect();
    card(ui, pal, "Built in", |ui| {
        for (i, e) in builtins.iter().enumerate() {
            entry_row(ui, pal, p, e, i == 0, out);
        }
    });
    card(ui, pal, "Yours", |ui| {
        if files.is_empty() {
            let spec = RowSpec::new(
                "No presets yet.",
                "Save the current settings to make one.",
                0.0,
            );
            row_frame(ui, pal, true, spec, |_| {});
        }
        for (i, e) in files.iter().enumerate() {
            entry_row(ui, pal, p, e, i == 0, out);
        }
    });
}

fn entry_row(
    ui: &mut Ui,
    pal: &Palette,
    p: &mut PresetsState,
    e: &Entry,
    first: bool,
    out: &mut Vec<Action>,
) {
    match (&p.mode, &e.path) {
        (Mode::Renaming(f), Some(path)) if f == path => rename_row(ui, pal, p, e, first, out),
        (Mode::ConfirmDelete(f), Some(path)) if f == path => delete_row(ui, pal, p, e, first, out),
        _ => plain_row(ui, pal, p, e, first, out),
    }
}

fn plain_row(
    ui: &mut Ui,
    pal: &Palette,
    p: &mut PresetsState,
    e: &Entry,
    first: bool,
    out: &mut Vec<Action>,
) {
    let a = e.allowed();
    let buttons = [a.apply, a.copy, a.rename, a.delete]
        .into_iter()
        .filter(|on| *on)
        .count();
    let control_w = buttons as f32 * BUTTON_W + if e.in_use { 60.0 } else { 0.0 };
    let spec = RowSpec::new(&e.name, &e.summary, control_w).muted(e.kind == Kind::Broken);
    row_frame(ui, pal, first, spec, |ui| {
        // Right to left: Delete is the rightmost.
        if a.delete && action_button(ui, pal, "Delete", true).clicked() {
            p.begin_delete(e);
        }
        if a.rename && pill_button(ui, true, "Rename").clicked() {
            p.begin_rename(e);
        }
        let preset = e.preset.as_ref();
        if a.copy && pill_button(ui, true, "Copy").clicked() {
            if let Some(preset) = preset {
                out.push(Action::Presets(PresetAction::Copy(Box::new(
                    preset.clone(),
                ))));
            }
        }
        if a.apply && pill_button(ui, true, "Apply").clicked() {
            if let Some(preset) = preset {
                out.push(Action::Presets(PresetAction::Apply(Box::new(
                    preset.clone(),
                ))));
            }
        }
        if e.in_use {
            ui.label(
                RichText::new("In use")
                    .font(theme::regular(HINT_SIZE))
                    .color(pal.weak),
            );
        }
    });
}

/// The name of a saved preset turned into a field, with Save and Cancel.
fn rename_row(
    ui: &mut Ui,
    pal: &Palette,
    p: &mut PresetsState,
    e: &Entry,
    first: bool,
    out: &mut Vec<Action>,
) {
    let Some(file) = e.path.clone() else { return };
    row_frame(
        ui,
        pal,
        first,
        RowSpec::new("Rename", &e.name, 380.0),
        |ui| {
            let rename = |p: &PresetsState, out: &mut Vec<Action>| {
                out.push(Action::Presets(PresetAction::Rename {
                    file: file.clone(),
                    name: p.field.clone(),
                    replace: false,
                }));
            };
            if pill_button(ui, true, "Cancel").clicked() {
                p.close_asking();
                return;
            }
            if pill_button(ui, true, "Save").clicked() {
                rename(p, out);
            }
            match name_field(ui, p, 220.0) {
                Some(true) => rename(p, out),
                Some(false) => p.close_asking(),
                None => {}
            }
        },
    );
}

/// "Delete “Evening”? [Delete] [Keep]" in place of the row.
fn delete_row(
    ui: &mut Ui,
    pal: &Palette,
    p: &mut PresetsState,
    e: &Entry,
    first: bool,
    out: &mut Vec<Action>,
) {
    let Some(file) = e.path.clone() else { return };
    let question = format!("Delete \u{201c}{}\u{201d}?", e.name);
    row_frame(ui, pal, first, RowSpec::new(&question, "", 170.0), |ui| {
        if pill_button(ui, true, "Keep").clicked() {
            p.close_asking();
            return;
        }
        if action_button(ui, pal, "Delete", true).clicked() {
            out.push(Action::Presets(PresetAction::Delete {
                file,
                name: e.name.clone(),
            }));
        }
    });
}

/// The card that replaces the top of the page after a paste. Returns false once it is closed.
fn preview_card(ui: &mut Ui, pal: &Palette, prev: &Preview, out: &mut Vec<Action>) -> bool {
    let mut keep = true;
    card_with(ui, pal, &prev.title(), Role::Hero, |ui| {
        ui.add_space(8.0);
        ui.label(RichText::new(prev.summary()).font(theme::semibold(12.5)));
        ui.add_space(4.0);
        if prev.scrolls() {
            ScrollArea::vertical()
                .id_salt("preset-preview-rows")
                .max_height(LINE_H * SCROLL_AFTER as f32)
                .show(ui, |ui| change_lines(ui, pal, &prev.rows));
        } else {
            change_lines(ui, pal, &prev.rows);
        }
        notes(ui, pal, prev);
        ui.add_space(8.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if pill_button(ui, true, "Cancel").clicked() {
                keep = false;
            }
            if pill_button(ui, prev.can_apply(), "Apply").clicked() {
                out.push(Action::Presets(PresetAction::Apply(Box::new(
                    prev.preset.clone(),
                ))));
            }
            if pill_button(ui, true, "Save as preset").clicked() {
                out.push(Action::Presets(PresetAction::SavePreset {
                    preset: Box::new(prev.preset.clone()),
                    replace: false,
                }));
            }
        });
        ui.add_space(8.0);
    });
    keep
}

fn change_lines(ui: &mut Ui, pal: &Palette, rows: &[ChangeRow]) {
    for r in rows {
        ui.horizontal(|ui| {
            ui.set_min_height(LINE_H);
            ui.label(RichText::new(&r.label).font(theme::regular(12.5)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{}  \u{2192}  {}", r.from, r.to))
                        .font(theme::regular(12.5))
                        .color(pal.weak),
                );
            });
        });
    }
}

fn notes(ui: &mut Ui, pal: &Palette, prev: &Preview) {
    if prev.notes.is_empty() {
        return;
    }
    ui.add_space(8.0);
    ui.label(RichText::new(prev.notes_title()).font(theme::semibold(12.5)));
    for n in &prev.notes {
        ui.label(RichText::new(n).font(theme::regular(12.0)).color(pal.weak));
    }
    if let Some(more) = prev.more_text() {
        ui.label(
            RichText::new(more)
                .font(theme::regular(12.0))
                .color(pal.weak),
        );
    }
}
