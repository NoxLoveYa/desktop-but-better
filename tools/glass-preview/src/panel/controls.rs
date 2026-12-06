//! The switches, the layers demo block, the buttons and the parameter sliders of the panel.

use egui::{RichText, Slider};

use super::{Action, PanelOut, PanelStats, READ_ONLY_KEYS};
use crate::settings::{Card, Field, SchemeMode, Settings};

pub(super) fn switches(
    ui: &mut egui::Ui,
    s: &mut Settings,
    stats: &PanelStats,
    live: bool,
    out: &mut PanelOut,
) {
    check_switches(ui, s, live, out);
    card_picker(ui, s, out);
    scheme_picker(ui, s, out);
    scheme_line(ui, s, stats);
    blur_line(ui, stats);
}

fn check_switches(ui: &mut egui::Ui, s: &mut Settings, live: bool, out: &mut PanelOut) {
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
}

fn card_picker(ui: &mut egui::Ui, s: &mut Settings, out: &mut PanelOut) {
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

fn scheme_picker(ui: &mut egui::Ui, s: &mut Settings, out: &mut PanelOut) {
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
}

fn scheme_line(ui: &mut egui::Ui, s: &Settings, stats: &PanelStats) {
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
}

fn blur_line(ui: &mut egui::Ui, stats: &PanelStats) {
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
pub(super) fn demo_block(
    ui: &mut egui::Ui,
    s: &mut Settings,
    stats: &PanelStats,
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

pub(super) fn buttons(ui: &mut egui::Ui, out: &mut PanelOut) {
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

pub(super) fn slider(
    ui: &mut egui::Ui,
    f: &Field,
    s: &mut Settings,
    defaults: &Settings,
    out: &mut PanelOut,
) {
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
