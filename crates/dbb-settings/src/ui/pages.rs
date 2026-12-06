//! The content of each page. General, Appearance, Top bar and Dock come from the row table; Presets, Pinned apps, Advanced
//! and About are drawn by hand.

use crate::{
    page::Page,
    pins,
    rows::{rows_of, Row},
};
use egui::{Align2, CornerRadius, Sense, Ui};

use super::theme;
use super::widgets::{
    action_button, card, pill_button, row_frame, table_card, value_text, RowSpec,
};
use super::{Action, UiState, View, PREVIEW_H, PREVIEW_PAD};

pub fn show(ui: &mut Ui, state: &mut UiState, view: &View, out: &mut Vec<Action>) {
    match state.page {
        Page::Presets => super::presets::show(ui, state, view, out),
        Page::Pinned => pinned(ui, view, out),
        Page::Advanced => advanced(ui, state, view, out),
        Page::About => about(ui, view, out),
        page => rows_page(ui, state, view, page, out),
    }
}

fn rows_page(ui: &mut Ui, state: &mut UiState, view: &View, page: Page, out: &mut Vec<Action>) {
    let rows: Vec<&Row> = rows_of(page).collect();
    let mut start = 0;
    while start < rows.len() {
        let card = rows[start].card;
        let end = rows[start..]
            .iter()
            .position(|r| r.card != card)
            .map_or(rows.len(), |n| start + n);
        // The live preview sits at the top of the first card of the Appearance page.
        let mut preview = |ui: &mut Ui| appearance_preview(ui, view);
        let header = (page == Page::Appearance && start == 0)
            .then_some(&mut preview as &mut dyn FnMut(&mut Ui));
        table_card(
            ui,
            &view.pal,
            state,
            view.settings,
            card,
            &rows[start..end],
            header,
            out,
        );
        start = end;
    }
}

/// The live preview strip (W15b): a rounded image of a sample backdrop (or the wallpaper) with a glass pill drawn by
/// `dbb_glass` from the current settings (`preview.rs` renders it into an egui texture, only when something changed).
fn appearance_preview(ui: &mut Ui, view: &View) {
    let pal = &view.pal;
    ui.add_space(PREVIEW_PAD);
    let size = egui::vec2(ui.available_width() - 2.0 * PREVIEW_PAD, PREVIEW_H);
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), PREVIEW_H), Sense::hover());
    let image = egui::Rect::from_min_size(egui::pos2(rect.left() + PREVIEW_PAD, rect.top()), size);
    match view.preview {
        Some(id) => {
            egui::Image::new(egui::load::SizedTexture::new(id, size))
                .corner_radius(CornerRadius::same(8))
                .paint_at(ui, image);
        }
        None => {
            ui.painter()
                .rect_filled(image, CornerRadius::same(8), pal.control);
            ui.painter().text(
                image.center(),
                Align2::CENTER_CENTER,
                "Preview unavailable",
                theme::regular(12.0),
                pal.weak,
            );
        }
    }
    ui.add_space(PREVIEW_PAD);
}

fn pinned(ui: &mut Ui, view: &View, out: &mut Vec<Action>) {
    let pal = &view.pal;
    let list = &view.settings.dock.pinned;
    card(ui, pal, "In the dock, left to right", |ui| {
        if list.is_empty() {
            let spec = RowSpec::new(
                "No apps pinned",
                "Add one below, or pin a running app from its dock menu.",
                0.0,
            );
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
                if pill_button(ui, i + 1 < list.len(), "Down").clicked() {
                    let mut next = list.clone();
                    if pins::move_down(&mut next, i) {
                        out.push(Action::SetPins(next));
                    }
                }
                if pill_button(ui, i > 0, "Up").clicked() {
                    let mut next = list.clone();
                    if pins::move_up(&mut next, i) {
                        out.push(Action::SetPins(next));
                    }
                }
            });
        }
    });
    ui.horizontal(|ui| {
        if pill_button(ui, !view.env.picking, "Add an app\u{2026}").clicked() {
            out.push(Action::AddPin);
        }
    });
}

/// Which settings window opens (a row of the table), and the button that opens the other one now.
fn settings_window_cards(ui: &mut Ui, state: &mut UiState, view: &View, out: &mut Vec<Action>) {
    let pal = &view.pal;
    let rows: Vec<&Row> = rows_of(Page::Advanced).collect();
    table_card(
        ui,
        pal,
        state,
        view.settings,
        "Settings window",
        &rows,
        None,
        out,
    );
    card(ui, pal, "", |ui| {
        let spec = RowSpec::new(
            "Open the other settings window",
            "Both windows edit the same settings, so you can compare them.",
            90.0,
        );
        row_frame(ui, pal, true, spec, |ui| {
            if action_button(ui, pal, "Open", false).clicked() {
                out.push(Action::OpenOtherApp);
            }
        });
    });
}

fn advanced(ui: &mut Ui, state: &mut UiState, view: &View, out: &mut Vec<Action>) {
    let pal = &view.pal;
    let logs = view
        .env
        .logs_dir
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let file = view
        .env
        .settings_file
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    settings_window_cards(ui, state, view, out);
    card(ui, pal, "Files", |ui| {
        let spec = RowSpec::new("Log folder", &logs, 90.0).enabled(view.env.logs_dir.is_some());
        row_frame(ui, pal, true, spec, |ui| {
            if action_button(ui, pal, "Open", false).clicked() {
                out.push(Action::OpenLogs);
            }
        });
        let spec =
            RowSpec::new("Settings file", &file, 90.0).enabled(view.env.settings_file.is_some());
        row_frame(ui, pal, false, spec, |ui| {
            if action_button(ui, pal, "Open", false).clicked() {
                out.push(Action::OpenSettingsFile);
            }
        });
    });
    card(ui, pal, "Windows taskbar", |ui| {
        let hint =
            "Runs dbb --restore. Use it when the taskbar stays hidden after dbb has stopped.";
        row_frame(
            ui,
            pal,
            true,
            RowSpec::new("Restore the Windows taskbar", hint, 110.0),
            |ui| {
                if action_button(ui, pal, "Restore", false).clicked() {
                    out.push(Action::RestoreTaskbar);
                }
            },
        );
    });
    card(ui, pal, "Reset", |ui| {
        let hint = "Every setting goes back to its default. Pinned apps are kept; the old file is copied to settings.json.bak.";
        row_frame(
            ui,
            pal,
            true,
            RowSpec::new("Reset settings", hint, 200.0),
            |ui| {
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
            },
        );
    });
}

fn about(ui: &mut Ui, view: &View, out: &mut Vec<Action>) {
    let pal = &view.pal;
    card(ui, pal, "", |ui| {
        let name = RowSpec::new(
            "desktop-but-better",
            "A top bar and a dock for Windows, drawn with Liquid Glass.",
            160.0,
        );
        row_frame(ui, pal, true, name, |ui| {
            value_text(ui, pal, concat!("Version ", env!("CARGO_PKG_VERSION")))
        });
        row_frame(ui, pal, false, RowSpec::new("Licence", "", 160.0), |ui| {
            value_text(ui, pal, "GPL-3.0-only")
        });
        let credits = RowSpec::new(
            "Credits",
            "Techniques and fixes learned from other projects.",
            90.0,
        )
        .enabled(view.env.credits.is_some());
        row_frame(ui, pal, false, credits, |ui| {
            if action_button(ui, pal, "Open", false).clicked() {
                out.push(Action::OpenCredits);
            }
        });
    });
}
