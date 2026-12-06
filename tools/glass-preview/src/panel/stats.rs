//! The live numbers block and the backdrop controls of the panel.

use std::time::Duration;

use egui::Grid;

use super::{Action, PanelOut, PanelStats};
use crate::settings::Settings;

pub(super) fn stats_block(ui: &mut egui::Ui, s: &PanelStats) {
    Grid::new("stats")
        .num_columns(2)
        .spacing([12.0, 2.0])
        .show(ui, |ui| {
            render_row(ui, s);
            gpu_row(ui, s);
            backdrop_rows(ui, s);
            refresh_rows(ui, s);
            affinity_row(ui, s);
            bubble_row(ui, s);
            present_row(ui, s);
        });
}

fn render_row(ui: &mut egui::Ui, s: &PanelStats) {
    ui.label("Render");
    if s.fps > 0.0 {
        ui.label(format!(
            "{:.0} fps, {:.2} ms between frames, CPU {:.2} ms",
            s.fps, s.interval_ms, s.cpu_ms
        ));
    } else {
        ui.label(format!(
            "idle (CPU {:.2} ms for the last frame), {} frames",
            s.cpu_ms, s.renders
        ));
    }
    ui.end_row();
}

fn gpu_row(ui: &mut egui::Ui, s: &PanelStats) {
    ui.label("GPU");
    if s.gpu.is_empty() {
        ui.label("no timestamp queries");
    } else {
        let total: f64 = s.gpu.iter().map(|(_, t)| t).sum();
        let parts: Vec<String> = s.gpu.iter().map(|(n, t)| format!("{n} {t:.1}")).collect();
        ui.label(format!("{} = {total:.1} us", parts.join(" + ")));
    }
    ui.end_row();
}

fn backdrop_rows(ui: &mut egui::Ui, s: &PanelStats) {
    ui.label("Backdrop");
    if s.live {
        match &s.live_stats {
            Some(c) => {
                ui.label(format!(
                    "LIVE (DWM thumbnail mirror{}): frame age {:.1} ms",
                    if c.paused { ", paused" } else { "" },
                    ms(c.last_age)
                ));
                ui.end_row();
                ui.label("");
                ui.label(format!(
                    "frames {} from the OS, {} published, {} drawn, {} stale, {} unchanged ({} of them same pixels), {} skipped",
                    c.os_frames, c.published, c.drawn, c.stale, c.clean, c.unchanged, c.skipped
                ));
            }
            None => {
                ui.label("LIVE: starting");
            }
        }
    } else {
        let age = s.snapshot_age.map_or("none yet".to_string(), |a| {
            format!("{:.1} s old", a.as_secs_f64())
        });
        ui.label(format!("snapshot, {age}"));
    }
    ui.end_row();
}

fn refresh_rows(ui: &mut egui::Ui, s: &PanelStats) {
    if !s.live && s.refresh.count > 0 {
        ui.label("Last full refresh");
        ui.label(format!(
            "bubble hidden {:.1} ms (max {:.1}) with {}, of which grab {:.1} ms; {} refreshes",
            ms(s.refresh.last_hidden),
            ms(s.refresh.max_hidden),
            s.refresh.method,
            ms(s.refresh.last_grab),
            s.refresh.count
        ));
        ui.end_row();
    }
    if !s.live && s.refresh.around_count > 0 {
        ui.label("Last drop refresh");
        ui.label(format!(
            "bubble never hidden, grab {:.1} ms; {} drop refreshes",
            ms(s.refresh.last_around),
            s.refresh.around_count
        ));
        ui.end_row();
    }
}

fn affinity_row(ui: &mut egui::Ui, s: &PanelStats) {
    ui.label("Display affinity");
    ui.label(format!(
        "bubble {}, panel {}",
        s.affinity_bubble, s.affinity_panel
    ));
    ui.end_row();
}

fn bubble_row(ui: &mut egui::Ui, s: &PanelStats) {
    ui.label("Bubble");
    ui.label(format!(
        "glass {}x{} px, window {}x{} at ({}, {})",
        s.glass_size[0],
        s.glass_size[1],
        s.window_size[0],
        s.window_size[1],
        s.window_pos.0,
        s.window_pos.1
    ));
    ui.end_row();
}

fn present_row(ui: &mut egui::Ui, s: &PanelStats) {
    if let Some(p) = &s.present {
        ui.label("Present");
        ui.label(format!(
            "DirectComposition, {} alpha, {}, {}, {} ({})",
            p.alpha_mode, p.format, p.present_mode, p.adapter, p.backend
        ));
        ui.end_row();
    }
}

/// Snapshot (default) and live backdrop controls.
pub(super) fn backdrop_block(
    ui: &mut egui::Ui,
    s: &mut Settings,
    stats: &PanelStats,
    live: &mut bool,
    out: &mut PanelOut,
) {
    ui.horizontal_wrapped(|ui| {
        let label = format!("Refresh backdrop ({})", stats.hotkey);
        if ui
            .add_enabled(!*live, egui::Button::new(label))
            .on_hover_text(
                "Clean refresh: cloaks the bubble for about one display frame, grabs the desktop, \
                 shows the new frame and uncloaks it",
            )
            .clicked()
        {
            out.actions.push(Action::RefreshBackdrop);
        }
        if ui
            .add_enabled(
                !*live,
                egui::Checkbox::new(
                    &mut s.auto_refresh_on_drop,
                    "Auto-refresh around bubble on drop",
                ),
            )
            .on_hover_text(
                "When you let go of the bubble, re-grab the desktop everywhere except under the \
                 bubble. The bubble is never hidden, so nothing flickers; the pixels under it \
                 keep their last clean version.",
            )
            .changed()
        {
            out.changed = true;
        }
    });
    ui.checkbox(live, "Live backdrop").on_hover_text(
        "The glass follows what moves behind it. A window of ours under the bubble mirrors the \
         desktop (DWM thumbnails); no window gets a display affinity. Off by default, never saved.",
    );
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}
