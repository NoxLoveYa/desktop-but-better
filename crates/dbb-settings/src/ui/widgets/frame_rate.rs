//! The Animation frame rate card of Appearance > Motion: one slider per connected monitor (`motion.fps_ratio`).

use dbb_config::Settings;
use egui::{RichText, Ui};

use super::slider::slider_bar;
use super::{card, row_frame, RowSpec, HINT_SIZE};
use crate::fps::{self, Display};
use crate::ui::theme::{self, Palette};
use crate::ui::Action;

/// The slider's track, and the value text left of it (`75 % · 108 fps of 144 Hz`).
const BAR_W: f32 = 140.0;
const VALUE_W: f32 = 170.0;

/// The card. A monitor that is not connected has no row and keeps its stored value (`fps::with_percent`). The rows follow
/// `motion.animations` as the speed row does.
pub fn fps_card(
    ui: &mut Ui,
    pal: &Palette,
    settings: &Settings,
    monitors: &[Display],
    out: &mut Vec<Action>,
) {
    let ratios = &settings.motion.fps_ratio;
    let enabled = settings.motion.animations;
    card(ui, pal, "Animation frame rate", |ui| {
        let intro = RowSpec::new(
            "Limit the frames the animations draw",
            "The dock and the top bar animations draw at most this share of each monitor's refresh rate (half by default, never below 60 frames a second and never above the monitor's refresh rate). They keep their timing and draw fewer frames, which costs the GPU and Windows' compositor less.",
            0.0,
        )
        .enabled(enabled);
        row_frame(ui, pal, true, intro, |_| {});
        for d in monitors {
            let ratio = ratios.get(&d.device);
            let (label, detail) = (fps::label(d), fps::detail(d));
            let spec = RowSpec::new(&label, &detail, BAR_W + VALUE_W + 12.0).enabled(enabled);
            row_frame(ui, pal, false, spec, |ui| {
                // The row is right-to-left: the first widget added is the rightmost.
                let (changed, released) = slider_bar(
                    ui,
                    pal,
                    BAR_W,
                    &fps::percent_range(),
                    fps::STEP_PERCENT,
                    fps::percent(ratio),
                );
                ui.label(
                    RichText::new(fps::value_text(ratio, d.refresh_hz))
                        .font(theme::regular(HINT_SIZE))
                        .color(pal.weak),
                );
                if let Some(percent) = changed {
                    out.push(Action::SetFpsRatio(fps::with_percent(
                        ratios, &d.device, percent,
                    )));
                }
                if released {
                    out.push(Action::WriteNow);
                }
            });
        }
    });
}
