//! The control panel UI (egui): live numbers, switches, buttons and one slider per parameter.

use std::time::Duration;

use egui::{CollapsingHeader, Grid, RichText, ScrollArea, Slider};

use crate::{
    capture::{CaptureInfo, CaptureStats},
    gfx::PresentInfo,
    settings::{Card, Field, Group, Settings, FIELDS},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    SaveSettings,
    LoadSettings,
    ResetAll,
    SaveFrame,
    RefreshBackdrop,
}

/// What the last backdrop refreshes cost.
#[derive(Default, Clone, Copy)]
pub struct RefreshStats {
    pub count: u64,
    /// Bubble hidden: from the hide call to the show call returning.
    pub last_hidden: Duration,
    pub max_hidden: Duration,
    /// Inside that: new capture session, first frame, copy, session stopped.
    pub last_grab: Duration,
    pub method: &'static str,
    /// Drop refreshes that kept the bubble on screen (grab around it), and the last one's
    /// grab time.
    pub around_count: u64,
    pub last_around: Duration,
}

#[derive(Default, Clone)]
pub struct PanelStats {
    /// Renders per second while the bubble is active; 0 when idle.
    pub fps: f32,
    /// Time between the last two renders.
    pub interval_ms: f32,
    /// CPU time of the last render call (encode, submit, present).
    pub cpu_ms: f32,
    pub renders: u64,
    /// GPU microseconds per pass.
    pub gpu: Vec<(&'static str, f64)>,
    /// Live backdrop mode: the capture session numbers.
    pub capture: Option<CaptureStats>,
    pub capture_info: Option<CaptureInfo>,
    pub live: bool,
    pub snapshot_age: Option<Duration>,
    pub refresh: RefreshStats,
    pub hotkey: String,
    pub affinity_bubble: String,
    pub affinity_panel: String,
    pub glass_size: [u32; 2],
    pub window_size: [u32; 2],
    pub window_pos: (i32, i32),
    pub present: Option<PresentInfo>,
}

pub struct PanelOut {
    pub changed: bool,
    pub actions: Vec<Action>,
}

pub fn show(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    defaults: &Settings,
    stats: &PanelStats,
    status: &str,
    live: &mut bool,
) -> PanelOut {
    let mut out = PanelOut {
        changed: false,
        actions: Vec::new(),
    };
    egui::CentralPanel::default().show(ui, |ui| {
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().slider_width = 170.0;
            ui.heading("Liquid Glass preview");
            ui.label(
                RichText::new("Drag the bubble with the left mouse button; wheel over it resizes.")
                    .weak(),
            );
            ui.add_space(4.0);
            stats_block(ui, stats);
            ui.separator();
            backdrop_block(ui, settings, stats, live, &mut out);
            ui.separator();
            switches(ui, settings, *live, &mut out);
            ui.separator();
            buttons(ui, &mut out);
            if !status.is_empty() {
                ui.label(RichText::new(status).italics());
            }
            ui.separator();
            for group in Group::ALL {
                CollapsingHeader::new(group.title())
                    .default_open(group != Group::Reference)
                    .show(ui, |ui| {
                        for field in FIELDS.iter().filter(|f| f.group == group) {
                            slider(ui, field, settings, defaults, &mut out);
                        }
                    });
            }
        });
    });
    out
}

fn stats_block(ui: &mut egui::Ui, s: &PanelStats) {
    Grid::new("stats")
        .num_columns(2)
        .spacing([12.0, 2.0])
        .show(ui, |ui| {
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

            ui.label("GPU");
            if s.gpu.is_empty() {
                ui.label("no timestamp queries");
            } else {
                let total: f64 = s.gpu.iter().map(|(_, t)| t).sum();
                let parts: Vec<String> =
                    s.gpu.iter().map(|(n, t)| format!("{n} {t:.1}")).collect();
                ui.label(format!("{} = {total:.1} us", parts.join(" + ")));
            }
            ui.end_row();

            ui.label("Backdrop");
            if s.live {
                match (&s.capture, &s.capture_info) {
                    (Some(c), Some(i)) => {
                        ui.label(format!(
                            "LIVE: copy {:.2} ms (avg {:.2}, max {:.2}), age {:.1} ms",
                            ms(c.last_copy),
                            ms(c.avg_copy),
                            ms(c.max_copy),
                            ms(c.last_age)
                        ));
                        ui.end_row();
                        ui.label("");
                        ui.label(format!(
                            "frames {} seen, {} copied, {} changed and published, {} re-reads; border hidden: {}, cursor hidden: {}, dirty regions: {}",
                            c.frames_seen,
                            c.frames_copied,
                            c.published,
                            c.rereads,
                            yes(i.border_hidden),
                            yes(i.cursor_hidden),
                            yes(i.dirty_regions)
                        ));
                    }
                    _ => {
                        ui.label("LIVE: starting");
                    }
                }
            } else {
                let age = s
                    .snapshot_age
                    .map_or("none yet".to_string(), |a| format!("{:.1} s old", a.as_secs_f64()));
                ui.label(format!("snapshot, {age}"));
            }
            ui.end_row();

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

            ui.label("Display affinity");
            ui.label(format!(
                "bubble {}, panel {}",
                s.affinity_bubble, s.affinity_panel
            ));
            ui.end_row();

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

            if let Some(p) = &s.present {
                ui.label("Present");
                ui.label(format!(
                    "DirectComposition, {} alpha, {}, {}, {} ({})",
                    p.alpha_mode, p.format, p.present_mode, p.adapter, p.backend
                ));
                ui.end_row();
            }
        });
}

/// Snapshot (default) and live backdrop controls.
fn backdrop_block(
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
    let response = ui
        .checkbox(
            live,
            "Live backdrop (pauses NVIDIA Instant Replay / some recorders)",
        )
        .on_hover_text(
            "Sets WDA_EXCLUDEFROMCAPTURE on the bubble so it can be captured live. NVIDIA's overlay \
             treats such a window as protected content and stops Instant Replay. Off by default, never saved.",
        );
    if *live {
        ui.label(
            RichText::new("Live: the bubble has a display affinity and is invisible to recorders.")
                .color(ui.visuals().warn_fg_color),
        );
    }
    let _ = response;
}

fn switches(ui: &mut egui::Ui, s: &mut Settings, live: bool, out: &mut PanelOut) {
    let mut check =
        |ui: &mut egui::Ui, enabled: bool, value: &mut bool, label: &str, hint: &str| {
            if ui
                .add_enabled(enabled, egui::Checkbox::new(value, label))
                .on_hover_text(hint)
                .changed()
            {
                out.changed = true;
            }
        };
    ui.horizontal_wrapped(|ui| {
        check(
            ui,
            true,
            &mut s.blur_enabled,
            "blur",
            "Gaussian pre-blur of the backdrop",
        );
        let mut half = s.glass.blur_half_res;
        check(
            ui,
            true,
            &mut half,
            "blur half-res",
            "Run the blur at half resolution",
        );
        s.glass.blur_half_res = half;
        check(
            ui,
            true,
            &mut s.use_reference,
            "reference shader",
            "The original shader from the video, for A/B",
        );
    });
    ui.horizontal_wrapped(|ui| {
        let mut rect = s.glass.debug_rect;
        check(
            ui,
            true,
            &mut rect,
            "show draw rect",
            "Magenta outline of the draw rect (glass + margin)",
        );
        s.glass.debug_rect = rect;
        check(
            ui,
            live,
            &mut s.pause_capture,
            "pause capture",
            "Live backdrop only: freeze the live capture. The snapshot backdrop is always frozen.",
        );
    });
    ui.horizontal(|ui| {
        ui.label("test card");
        for card in [Card::Off, Card::Dark, Card::Light] {
            if ui.selectable_label(s.card == card, card.name()).clicked() && s.card != card {
                s.card = card;
                out.changed = true;
            }
        }
    });
}

fn buttons(ui: &mut egui::Ui, out: &mut PanelOut) {
    ui.horizontal_wrapped(|ui| {
        for (label, action) in [
            ("Reset all to defaults", Action::ResetAll),
            ("Save settings", Action::SaveSettings),
            ("Load settings", Action::LoadSettings),
            ("Save frame PNG", Action::SaveFrame),
        ] {
            if ui.button(label).clicked() {
                out.actions.push(action);
            }
        }
    });
}

fn slider(ui: &mut egui::Ui, f: &Field, s: &mut Settings, defaults: &Settings, out: &mut PanelOut) {
    ui.horizontal(|ui| {
        let before = (f.get)(s);
        let mut v = before;
        let mut slider = Slider::new(&mut v, f.min..=f.max).text(f.label);
        if f.integer {
            slider = slider.integer();
        }
        if f.log {
            slider = slider.logarithmic(true);
        }
        let mut response = ui.add(slider);
        if !f.hint.is_empty() {
            response = response.on_hover_text(f.hint);
        }
        // egui re-rounds f32 values it is handed and then reports "changed" every frame; only
        // a real difference counts, or the whole app would redraw in a loop.
        if response.changed() && (v - before).abs() > 1e-5 * before.abs().max(1.0) {
            (f.set)(s, v);
            out.changed = true;
        }
        let modified = !f.is_default(s, defaults);
        if ui
            .add_enabled(modified, egui::Button::new("reset").small())
            .on_hover_text("Back to the default")
            .clicked()
        {
            (f.set)(s, (f.get)(defaults));
            out.changed = true;
        }
    });
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn yes(b: bool) -> &'static str {
    if b {
        "yes"
    } else {
        "no"
    }
}
