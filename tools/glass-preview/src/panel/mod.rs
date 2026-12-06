//! The control panel UI (egui): live numbers, switches, buttons and one slider per parameter.

mod controls;
mod stats;

use std::time::Duration;

use egui::{CollapsingHeader, RichText, ScrollArea};

use self::{
    controls::{buttons, demo_block, slider, switches},
    stats::{backdrop_block, stats_block},
};
use crate::{
    demo::DemoFacts,
    gfx::PresentInfo,
    settings::{Group, Settings, FIELDS},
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
