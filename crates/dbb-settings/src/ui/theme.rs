//! Colours, fonts and egui style of the window. The cards, controls and text are drawn over the glass, so the fills are
//! translucent white (dark scheme) or translucent white and black (light scheme); `panel_fill` is clear.

use std::sync::Arc;

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle, Theme, Visuals};

/// Every colour the window uses, for one scheme.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    pub text: Color32,
    pub weak: Color32,
    /// Text on the accent colour.
    pub on_accent: Color32,
    pub accent: Color32,
    pub danger: Color32,
    pub card_fill: Color32,
    pub card_stroke: Color32,
    pub divider: Color32,
    pub sidebar_fill: Color32,
    pub hover: Color32,
    /// Buttons, combo boxes, text fields and slider tracks.
    pub control: Color32,
    pub control_hover: Color32,
    pub control_active: Color32,
    /// The opaque page behind everything, used only when the glass is not available.
    pub page: Color32,
    /// Popups (the open list of a combo box) are opaque so the text stays readable over any backdrop.
    pub popup: Color32,
}

const ACCENT: Color32 = Color32::from_rgb(10, 132, 255);
const DANGER_DARK: Color32 = Color32::from_rgb(255, 105, 97);
const DANGER_LIGHT: Color32 = Color32::from_rgb(200, 38, 38);

pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            dark,
            text: Color32::from_rgb(244, 244, 246),
            weak: Color32::from_white_alpha(150),
            on_accent: Color32::WHITE,
            accent: ACCENT,
            danger: DANGER_DARK,
            card_fill: Color32::from_white_alpha(18),
            card_stroke: Color32::from_white_alpha(30),
            divider: Color32::from_white_alpha(22),
            sidebar_fill: Color32::from_black_alpha(46),
            hover: Color32::from_white_alpha(20),
            control: Color32::from_white_alpha(28),
            control_hover: Color32::from_white_alpha(44),
            control_active: Color32::from_white_alpha(62),
            page: Color32::from_rgb(30, 30, 35),
            popup: Color32::from_rgb(52, 52, 60),
        }
    } else {
        Palette {
            dark,
            text: Color32::from_rgb(22, 22, 26),
            weak: Color32::from_black_alpha(140),
            on_accent: Color32::WHITE,
            accent: ACCENT,
            danger: DANGER_LIGHT,
            card_fill: Color32::from_white_alpha(150),
            card_stroke: Color32::from_black_alpha(22),
            divider: Color32::from_black_alpha(20),
            sidebar_fill: Color32::from_black_alpha(14),
            hover: Color32::from_black_alpha(12),
            control: Color32::from_white_alpha(170),
            control_hover: Color32::from_white_alpha(215),
            control_active: Color32::from_white_alpha(245),
            page: Color32::from_rgb(238, 238, 243),
            popup: Color32::from_rgb(250, 250, 252),
        }
    }
}

fn visuals(p: &Palette) -> Visuals {
    let mut v = if p.dark { Visuals::dark() } else { Visuals::light() };
    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = p.popup;
    v.extreme_bg_color = p.control;
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.accent;
    v.selection.bg_fill = p.accent;
    v.selection.stroke = Stroke::new(1.0, p.on_accent);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(10);
    v.window_stroke = Stroke::new(1.0, p.card_stroke);
    let radius = CornerRadius::same(8);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.divider);
    v.widgets.noninteractive.corner_radius = radius;
    for (w, fill) in [
        (&mut v.widgets.inactive, p.control),
        (&mut v.widgets.hovered, p.control_hover),
        (&mut v.widgets.active, p.control_active),
        (&mut v.widgets.open, p.control_hover),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0, p.card_stroke);
        w.fg_stroke = Stroke::new(1.5, p.text);
        w.corner_radius = radius;
        w.expansion = 0.0;
    }
    v
}

/// Installs both schemes. `ctx.set_theme` then picks one.
pub fn install(ctx: &egui::Context) {
    ctx.set_visuals_of(Theme::Dark, visuals(&palette(true)));
    ctx.set_visuals_of(Theme::Light, visuals(&palette(false)));
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
        s.spacing.button_padding = egui::vec2(14.0, 6.0);
        s.spacing.interact_size.y = 30.0;
        s.spacing.slider_width = 180.0;
        s.spacing.combo_height = 360.0;
        for (style, size) in [(TextStyle::Body, 15.0), (TextStyle::Button, 15.0), (TextStyle::Small, 12.5), (TextStyle::Heading, 26.0)] {
            s.text_styles.insert(style, FontId::proportional(size));
        }
    });
    ctx.set_fonts(fonts());
}

/// egui's own fonts, with Segoe UI first for text and Segoe UI Symbol as a fallback for arrows and marks, when Windows has
/// them (it always does; a missing file leaves egui's fonts).
fn fonts() -> FontDefinitions {
    let mut defs = FontDefinitions::default();
    let windir = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("windir")).unwrap_or_else(|| "C:\\Windows".into());
    let folder = std::path::Path::new(&windir).join("Fonts");
    let load = |defs: &mut FontDefinitions, name: &str, file: &str| -> bool {
        match std::fs::read(folder.join(file)) {
            Ok(bytes) => {
                defs.font_data.insert(name.to_string(), Arc::new(FontData::from_owned(bytes)));
                true
            }
            Err(e) => {
                log::info!("font {file}: {e}");
                false
            }
        }
    };
    let ui = load(&mut defs, "segoe-ui", "segoeui.ttf");
    let symbols = load(&mut defs, "segoe-symbols", "seguisym.ttf");
    if let Some(list) = defs.families.get_mut(&FontFamily::Proportional) {
        if ui {
            list.insert(0, "segoe-ui".to_string());
        }
        if symbols {
            list.push("segoe-symbols".to_string());
        }
    }
    defs
}
