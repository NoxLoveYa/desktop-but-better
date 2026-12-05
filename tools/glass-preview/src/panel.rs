//! The control panel UI (egui): live numbers, switches, buttons and one slider per parameter.

use std::time::Duration;

use egui::{CollapsingHeader, Grid, RichText, ScrollArea, Slider};

use crate::{
    demo::DemoFacts,
    gfx::PresentInfo,
    settings::{Card, Field, Group, SchemeMode, Settings, FIELDS},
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

/// The blur Appearance resolved to, and the stage frame that holds it.
#[derive(Default, Clone, Copy)]
pub struct BlurStats {
    pub sigma_px: f32,
    pub decimation: u32,
    /// Pixels the blur reads beyond the draw rect (0 when the blur is off).
    pub reach_px: u32,
    pub margin: u32,
    /// Transparent frame around the glass: margin + reach, at least the minimum.
    pub stage_px: u32,
}

/// What the scheme logic measured and decided.
#[derive(Default, Clone, Copy)]
pub struct SchemeStats {
    /// Mean luma of the backdrop under the glass, 0..1.
    pub luma: Option<f32>,
    /// What auto decides from it (`true` = light).
    pub auto_light: Option<bool>,
    /// The scheme being drawn, 0 dark .. 1 light.
    pub value: f32,
    pub fading: bool,
}

/// What the live mirror counted (`dbb_win::backdrop::SourceCounters` plus the preview's own).
#[derive(Default, Clone, Copy)]
pub struct LiveStats {
    /// Frames the OS delivered to the mirror's capture session.
    pub os_frames: u64,
    /// Frames the mirror made available (new content).
    pub published: u64,
    /// Frames closed unread because the handler was busy.
    pub skipped: u64,
    /// Frames without a dirty rectangle (not read).
    pub clean: u64,
    /// Frames with dirty rectangles whose pixels equal the frame published last (counted in `clean` too).
    pub unchanged: u64,
    /// Frames put on the glass.
    pub drawn: u64,
    /// Frames dropped because the bubble had moved on (another region).
    pub stale: u64,
    /// OS composition time of the last drawn frame to its install.
    pub last_age: Duration,
    /// "Pause capture": the mirror is suspended.
    pub paused: bool,
}

/// Sliders that only show a value the app sets itself.
const READ_ONLY_KEYS: &[&str] = &["scheme"];

#[derive(Default, Clone)]
pub struct PanelStats {
    pub blur: BlurStats,
    pub scheme: SchemeStats,
    /// Renders per second while the bubble is active; 0 when idle.
    pub fps: f32,
    /// Time between the last two renders.
    pub interval_ms: f32,
    /// CPU time of the last render call (encode, submit, present).
    pub cpu_ms: f32,
    pub renders: u64,
    /// GPU microseconds per pass.
    pub gpu: Vec<dbb_glass::timer::PassTime>,
    /// The layers demo's plan, while it is drawing.
    pub demo: Option<DemoFacts>,
    /// Live backdrop mode: the mirror's numbers; `Some` exactly while it runs.
    pub live_stats: Option<LiveStats>,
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
            switches(ui, settings, stats, *live, &mut out);
            ui.separator();
            demo_block(ui, settings, stats, &mut out);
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
    ui.checkbox(live, "Live backdrop").on_hover_text(
        "The glass follows what moves behind it. A window of ours under the bubble mirrors the \
         desktop (DWM thumbnails); no window gets a display affinity. Off by default, never saved.",
    );
}

fn switches(
    ui: &mut egui::Ui,
    s: &mut Settings,
    stats: &PanelStats,
    live: bool,
    out: &mut PanelOut,
) {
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
        check(
            ui,
            !s.layers_demo,
            &mut s.use_reference,
            "reference shader",
            "The original shader from the video, for A/B. Off-limits while the layers demo is on.",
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
    ui.horizontal(|ui| {
        ui.label("scheme mode");
        for mode in SchemeMode::ALL {
            if ui
                .selectable_label(s.scheme_mode == mode, mode.name())
                .on_hover_text(match mode {
                    SchemeMode::Auto => "Follows the backdrop under the glass (hysteresis 0.45 / 0.55, 0.25 s cross-fade)",
                    SchemeMode::Light => "Pinned to the light scheme",
                    SchemeMode::Dark => "Pinned to the dark scheme",
                })
                .clicked()
                && s.scheme_mode != mode
            {
                s.scheme_mode = mode;
                out.changed = true;
            }
        }
    });
    let sc = &stats.scheme;
    let measured = sc.luma.map_or("not measured yet".to_string(), |l| {
        format!(
            "backdrop luma {l:.3} -> auto says {}",
            if sc.auto_light.unwrap_or(true) {
                "light"
            } else {
                "dark"
            }
        )
    });
    ui.label(format!(
        "scheme {:.2}{} ({}); {measured}",
        sc.value,
        if sc.fading { ", fading" } else { "" },
        s.scheme_mode.name()
    ));
    let b = &stats.blur;
    ui.label(if b.sigma_px > 0.0 {
        format!(
            "blur: sigma {:.1} px at 1/{} resolution, reads {} px beyond the draw rect; stage frame {} px (margin {} + reach {})",
            b.sigma_px, b.decimation, b.reach_px, b.stage_px, b.margin, b.reach_px
        )
    } else {
        format!("blur: off; stage frame {} px (margin {})", b.stage_px, b.margin)
    });
}

/// The layers demo: the bubble as a z-ordered scene (panel, icons, label, glass button).
fn demo_block(ui: &mut egui::Ui, s: &mut Settings, stats: &PanelStats, out: &mut PanelOut) {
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
    ui.label(RichText::new("Layers demo").strong());
    let was_on = s.layers_demo;
    check(
        ui,
        true,
        &mut s.layers_demo,
        "layers demo",
        "Draws the bubble as a scene: the glass panel with four icons and a label on top (sharp, \
         not refracted) and a glass button above them that refracts what is below it. Saved in \
         settings.json.",
    );
    if s.layers_demo && !was_on {
        // The reference shader has no scene path.
        s.use_reference = false;
    }
    let on = s.layers_demo;
    ui.horizontal_wrapped(|ui| {
        check(
            ui,
            on,
            &mut s.demo_glass_button,
            "glass button",
            "The glass button over the right end of the panel (z 20).",
        );
        check(
            ui,
            on && s.demo_glass_button,
            &mut s.demo_button_under_icons,
            "button under icons",
            "The button goes to z 5: the icons are drawn over it, sharp.",
        );
        check(
            ui,
            on,
            &mut s.demo_icons_under_panel,
            "icons under panel",
            "The icons go to z -10: the panel refracts and blurs them, and the button sees them too.",
        );
    });
    ui.label(match (&stats.demo, on) {
        (Some(f), _) => format!(
            "passes {} \u{b7} dependent glass {} \u{b7} work region {}",
            f.passes,
            f.dependent_glass,
            f.work_region
                .map_or("none".to_string(), |[w, h]| format!("{w}x{h}"))
        ),
        (None, true) => "demo on, waiting for a backdrop".to_string(),
        (None, false) => "demo off: the bubble is the single glass".to_string(),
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
        let read_only = READ_ONLY_KEYS.contains(&f.key);
        let mut response = ui.add_enabled(!read_only, slider);
        if !f.hint.is_empty() {
            response = response.on_hover_text(f.hint);
        }
        // egui re-rounds f32 values it is handed and then reports "changed" every frame; only
        // a real difference counts, or the whole app would redraw in a loop.
        if response.changed() && (v - before).abs() > 1e-5 * before.abs().max(1.0) {
            (f.set)(s, v);
            out.changed = true;
        }
        let modified = !read_only && !f.is_default(s, defaults);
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

