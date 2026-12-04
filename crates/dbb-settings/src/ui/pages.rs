//! The content of each page. General, Appearance, Top bar and Dock come from the row table; Pinned apps, Advanced and About
//! are drawn by hand.

use dbb_settings::{
    page::Page,
    pins,
    rows::{rows_of, Row},
};
use egui::{Align2, CornerRadius, RichText, Stroke, Ui};

use super::widgets::{action_button, card, row_frame, table_card, value_text, RowSpec};
use super::{Action, UiState, View};

pub fn show(ui: &mut Ui, state: &mut UiState, view: &View, out: &mut Vec<Action>) {
    match state.page {
        Page::Pinned => pinned(ui, view, out),
        Page::Advanced => advanced(ui, state, view, out),
        Page::About => about(ui, view, out),
        page => rows_page(ui, state, view, page, out),
    }
}

fn rows_page(ui: &mut Ui, state: &mut UiState, view: &View, page: Page, out: &mut Vec<Action>) {
    if page == Page::Appearance {
        appearance_preview(ui, view);
    }
    let rows: Vec<&Row> = rows_of(page).collect();
    let mut start = 0;
    while start < rows.len() {
        let card = rows[start].card;
        let end = rows[start..].iter().position(|r| r.card != card).map_or(rows.len(), |n| start + n);
        table_card(ui, &view.pal, state, view.settings, card, &rows[start..end], out);
        start = end;
    }
}

/// The place of the live preview strip of W15b (`crates/dbb-settings/src/appearance`): a mini dock drawn by
/// `dbb_glass::Scene` over the wallpaper, shown as an egui texture. Until then a plate of the same size says so.
fn appearance_preview(ui: &mut Ui, view: &View) {
    let pal = &view.pal;
    ui.add_space(4.0);
    ui.label(RichText::new("Preview").size(12.5).color(pal.weak));
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 110.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(12), pal.card_fill);
    ui.painter().rect_stroke(rect, CornerRadius::same(12), Stroke::new(1.0, pal.card_stroke), egui::StrokeKind::Inside);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        "A live preview of the dock will show here.",
        egui::FontId::proportional(13.5),
        pal.weak,
    );
    ui.add_space(12.0);
}

fn pinned(ui: &mut Ui, view: &View, out: &mut Vec<Action>) {
    let pal = &view.pal;
    let list = &view.settings.dock.pinned;
    card(ui, pal, "In the dock, left to right", |ui| {
        if list.is_empty() {
            let spec = RowSpec::new("No apps pinned", "Add one below, or pin a running app from its dock menu.", 0.0);
            row_frame(ui, pal, true, spec, |_| {});
        }
        for (i, pin) in list.iter().enumerate() {
            let name = pins::display_name(pin);
            let detail = pins::detail(pin);
            row_frame(ui, pal, i == 0, RowSpec::new(&name, &detail, 210.0), |ui| {
                // Right to left: the first button is the rightmost.
                if action_button(ui, pal, "Remove", true).clicked() {
                    let mut next = list.clone();
                    if pins::remove(&mut next, i) {
                        out.push(Action::SetPins(next));
                    }
                }
                let down = ui.add_enabled(i + 1 < list.len(), egui::Button::new("Down").min_size(egui::vec2(0.0, 30.0)));
                if down.clicked() {
                    let mut next = list.clone();
                    if pins::move_down(&mut next, i) {
                        out.push(Action::SetPins(next));
                    }
                }
                let up = ui.add_enabled(i > 0, egui::Button::new("Up").min_size(egui::vec2(0.0, 30.0)));
                if up.clicked() {
                    let mut next = list.clone();
                    if pins::move_up(&mut next, i) {
                        out.push(Action::SetPins(next));
                    }
                }
            });
        }
    });
    ui.horizontal(|ui| {
        let add = ui.add_enabled(!view.env.picking, egui::Button::new("Add an app\u{2026}").min_size(egui::vec2(0.0, 32.0)));
        if add.clicked() {
            out.push(Action::AddPin);
        }
    });
}

fn advanced(ui: &mut Ui, state: &mut UiState, view: &View, out: &mut Vec<Action>) {
    let pal = &view.pal;
    let logs = view.env.logs_dir.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
    let file = view.env.settings_file.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
    card(ui, pal, "Files", |ui| {
        let spec = RowSpec::new("Log folder", &logs, 90.0).enabled(view.env.logs_dir.is_some());
        row_frame(ui, pal, true, spec, |ui| {
            if action_button(ui, pal, "Open", false).clicked() {
                out.push(Action::OpenLogs);
            }
        });
        let spec = RowSpec::new("Settings file", &file, 90.0).enabled(view.env.settings_file.is_some());
        row_frame(ui, pal, false, spec, |ui| {
            if action_button(ui, pal, "Open", false).clicked() {
                out.push(Action::OpenSettingsFile);
            }
        });
    });
    card(ui, pal, "Windows taskbar", |ui| {
        let hint = "Runs dbb --restore. Use it when the taskbar stays hidden after dbb has stopped.";
        row_frame(ui, pal, true, RowSpec::new("Restore the Windows taskbar", hint, 110.0), |ui| {
            if action_button(ui, pal, "Restore", false).clicked() {
                out.push(Action::RestoreTaskbar);
            }
        });
    });
    card(ui, pal, "Reset", |ui| {
        let hint = "Every setting goes back to its default. Pinned apps are kept; the old file is copied to settings.json.bak.";
        row_frame(ui, pal, true, RowSpec::new("Reset settings", hint, 200.0), |ui| {
            if state.confirm_reset {
                if action_button(ui, pal, "Reset now", true).clicked() {
                    state.confirm_reset = false;
                    out.push(Action::ResetSettings);
                }
                if action_button(ui, pal, "Cancel", false).clicked() {
                    state.confirm_reset = false;
                }
            } else if action_button(ui, pal, "Reset\u{2026}", true).clicked() {
                state.confirm_reset = true;
            }
        });
    });
}

fn about(ui: &mut Ui, view: &View, out: &mut Vec<Action>) {
    let pal = &view.pal;
    card(ui, pal, "", |ui| {
        let name = RowSpec::new("desktop-but-better", "A top bar and a dock for Windows, drawn with Liquid Glass.", 160.0);
        row_frame(ui, pal, true, name, |ui| value_text(ui, pal, concat!("Version ", env!("CARGO_PKG_VERSION"))));
        row_frame(ui, pal, false, RowSpec::new("Licence", "", 160.0), |ui| value_text(ui, pal, "GPL-3.0-only"));
        let credits = RowSpec::new("Credits", "Techniques and fixes learned from other projects.", 90.0).enabled(view.env.credits.is_some());
        row_frame(ui, pal, false, credits, |ui| {
            if action_button(ui, pal, "Open", false).clicked() {
                out.push(Action::OpenCredits);
            }
        });
    });
}
