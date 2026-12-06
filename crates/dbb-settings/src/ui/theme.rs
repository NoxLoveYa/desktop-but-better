//! Colours, fonts and egui style of the window. The cards, controls and text are drawn over the glass, so the fills are
//! translucent white (dark scheme) or translucent white and black (light scheme); `panel_fill` is clear.

use std::sync::Arc;

use crate::Flavor;
use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle, Theme,
    Visuals,
};

/// The face of the whole window. One switch: change [`UI_FONT`] to move the window to the bars' font.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // the unused face is the other side of the switch
pub enum UiFont {
    /// Segoe UI from the Windows fonts folder (Regular, Semibold, Bold), egui's own font when a file is missing.
    SegoeUi,
    /// JetBrainsMono Nerd Font Mono, bundled in `dbb-win` (the bars' font).
    JetBrainsMono,
}

/// The face the window uses (owner, 2026-12-05: the bars' font).
pub const UI_FONT: UiFont = UiFont::JetBrainsMono;

/// Regular text of `size` points.
pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

/// Semibold text (the selected sidebar row).
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("ui-semibold".into()))
}

/// Bold text (titles).
pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("ui-bold".into()))
}

/// How the plates (the sidebar, the cards, the open list of a dropdown) are painted (`ui::skin`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    /// Plain egui fills: what the classic app has always drawn.
    Classic,
    /// The plates are also reported to the glass layer, which draws real glass under their veils.
    Glass,
}

/// Every colour the window uses, for one scheme.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub surface: Surface,
    pub dark: bool,
    pub text: Color32,
    pub weak: Color32,
    /// Text on the accent colour.
    pub on_accent: Color32,
    pub accent: Color32,
    pub danger: Color32,
    /// A tint over the whole glass body, under everything else: the "dark veil" of the window.
    pub veil: Color32,
    pub card_fill: Color32,
    /// A card that stands out (the preview of a pasted preset): the card's fill in the classic palette.
    pub hero_fill: Color32,
    pub divider: Color32,
    pub sidebar_fill: Color32,
    /// The selected sidebar row, and the ink on it.
    pub selected: Color32,
    pub selected_text: Color32,
    /// A hovered sidebar row or window button.
    pub hover: Color32,
    /// Buttons, dropdown pills and text fields.
    pub control: Color32,
    pub control_hover: Color32,
    pub control_active: Color32,
    /// The slider track.
    pub track: Color32,
    /// The toggle's track when it is off.
    pub toggle_off: Color32,
    /// The 1 px line round the window.
    pub hairline: Color32,
    /// The scroll bar's thumb (white about 30 %), and while the pointer is on it.
    pub scroll: Color32,
    pub scroll_hot: Color32,
    /// The opaque page behind everything, used only when the glass is not available.
    pub page: Color32,
    /// Popups (the open list of a dropdown) are opaque so the text stays readable over any backdrop.
    pub popup: Color32,
    /// The list of a dropdown: a dark glass veil (about 85 %) so text stays readable over busy content, its hairline,
    /// and the pill under the hovered row.
    pub menu_fill: Color32,
    pub menu_border: Color32,
    pub menu_hover: Color32,
}

/// The toggle's "on" colour and the selection colour: #3d7bff.
pub const ACCENT: Color32 = Color32::from_rgb(0x3d, 0x7b, 0xff);
const DANGER_DARK: Color32 = Color32::from_rgb(255, 105, 97);
const DANGER_LIGHT: Color32 = Color32::from_rgb(200, 38, 38);

pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            surface: Surface::Classic,
            dark,
            text: Color32::from_rgb(245, 245, 247),
            weak: Color32::from_white_alpha(153),
            on_accent: Color32::WHITE,
            accent: ACCENT,
            danger: DANGER_DARK,
            veil: Color32::from_black_alpha(70),
            card_fill: Color32::from_white_alpha(20),
            hero_fill: Color32::from_white_alpha(20),
            divider: Color32::from_white_alpha(18),
            sidebar_fill: Color32::from_white_alpha(10),
            selected: Color32::from_white_alpha(30),
            selected_text: Color32::from_rgb(245, 245, 247),
            hover: Color32::from_white_alpha(15),
            control: Color32::from_white_alpha(26),
            control_hover: Color32::from_white_alpha(40),
            control_active: Color32::from_white_alpha(54),
            track: Color32::from_white_alpha(64),
            toggle_off: Color32::from_white_alpha(66),
            hairline: Color32::from_white_alpha(46),
            scroll: Color32::from_white_alpha(77),
            scroll_hot: Color32::from_white_alpha(128),
            page: Color32::from_rgb(30, 30, 35),
            popup: Color32::from_rgb(52, 52, 60),
            menu_fill: Color32::from_rgba_unmultiplied(14, 14, 18, 217),
            menu_border: Color32::from_white_alpha(26),
            menu_hover: Color32::from_white_alpha(26),
        }
    } else {
        Palette {
            surface: Surface::Classic,
            dark,
            text: Color32::from_rgb(22, 22, 26),
            weak: Color32::from_black_alpha(140),
            on_accent: Color32::WHITE,
            accent: ACCENT,
            danger: DANGER_LIGHT,
            veil: Color32::from_white_alpha(40),
            card_fill: Color32::from_white_alpha(120),
            hero_fill: Color32::from_white_alpha(120),
            divider: Color32::from_black_alpha(18),
            sidebar_fill: Color32::from_white_alpha(60),
            selected: Color32::from_black_alpha(22),
            selected_text: Color32::from_rgb(22, 22, 26),
            hover: Color32::from_black_alpha(12),
            control: Color32::from_white_alpha(170),
            control_hover: Color32::from_white_alpha(215),
            control_active: Color32::from_white_alpha(245),
            track: Color32::from_black_alpha(55),
            toggle_off: Color32::from_black_alpha(55),
            hairline: Color32::from_black_alpha(40),
            scroll: Color32::from_black_alpha(77),
            scroll_hot: Color32::from_black_alpha(128),
            page: Color32::from_rgb(238, 238, 243),
            popup: Color32::from_rgb(250, 250, 252),
            menu_fill: Color32::from_rgba_unmultiplied(248, 248, 251, 224),
            menu_border: Color32::from_black_alpha(36),
            menu_hover: Color32::from_black_alpha(20),
        }
    }
}

/// The palette of `flavor` in the dark or the light scheme.
pub fn palette_for(flavor: Flavor, dark: bool) -> Palette {
    match flavor {
        Flavor::Classic => palette(dark),
        Flavor::Glass => glass_palette(if dark { 0.0 } else { 1.0 }, ACCENT, false),
    }
}

/// Alpha 0 to 1 as a byte.
fn alpha(a: f32) -> u8 {
    (a * 255.0).round().clamp(0.0, 255.0) as u8
}

/// The strength of a pressed plate against a hovered one (the shell's `PRESSED_FACTOR`).
const PRESSED: f32 = 1.6;

/// The palette of the glass app (`docs/settings-glass.md` 5.2 and 5.3): the ink of the shell's menus (white on dark glass,
/// black on light glass) and a veil per plate. `scheme` is 0 for dark and 1 for light, as in the shell's `Look`; between
/// the two every colour is interpolated, and `dark` flips at 0.5. `highlights` (`accent.highlights`) fills the selected
/// sidebar row with the accent.
pub fn glass_palette(scheme: f32, accent: Color32, highlights: bool) -> Palette {
    let t = scheme.clamp(0.0, 1.0);
    let (d, l) = (palette(true), palette(false));
    // Ink alphas (dark, light): white ink on dark glass, black on light.
    let ink = |dark: f32, light: f32| {
        lerp_color(
            Color32::from_white_alpha(alpha(dark)),
            Color32::from_black_alpha(alpha(light)),
            t,
        )
    };
    // Veils and fills that are white in both schemes.
    let white = |dark: f32, light: f32| {
        lerp_color(
            Color32::from_white_alpha(alpha(dark)),
            Color32::from_white_alpha(alpha(light)),
            t,
        )
    };
    let (hover, hover_light) = (0.17, 0.11);
    let on_accent = on_accent(accent);
    let text = ink(0.92, 0.92);
    let boost = |a: f32| (a * PRESSED).min(1.0);
    let control = (0.10, 0.55);
    Palette {
        surface: Surface::Glass,
        dark: t < 0.5,
        text,
        weak: ink(0.55, 0.55),
        on_accent,
        accent,
        danger: lerp_color(d.danger, l.danger, t),
        veil: lerp_color(d.veil, l.veil, t),
        card_fill: white(0.06, 0.35),
        hero_fill: white(0.10, 0.45),
        divider: ink(0.16, 0.12),
        sidebar_fill: white(0.04, 0.20),
        selected: if highlights {
            accent
        } else {
            ink(boost(hover), boost(hover_light))
        },
        selected_text: if highlights { on_accent } else { text },
        hover: ink(hover, hover_light),
        control: white(control.0, control.1),
        control_hover: white(boost(control.0), boost(control.1)),
        control_active: white(boost(boost(control.0)), boost(boost(control.1))),
        track: ink(0.22, 0.16),
        toggle_off: ink(0.22, 0.16),
        hairline: ink(0.16, 0.12),
        scroll: lerp_color(d.scroll, l.scroll, t),
        scroll_hot: lerp_color(d.scroll_hot, l.scroll_hot, t),
        page: lerp_color(d.page, l.page, t),
        popup: lerp_color(d.popup, l.popup, t),
        menu_fill: white(0.10, 0.45),
        menu_border: ink(0.16, 0.12),
        menu_hover: ink(hover, hover_light),
    }
}

/// The ink on the accent colour: white under a luma of 0.6, else near-black (the shell's `accent::on_accent`).
fn on_accent(accent: Color32) -> Color32 {
    let c = |v: u8| f32::from(v) / 255.0;
    let luma = 0.2126 * c(accent.r()) + 0.7152 * c(accent.g()) + 0.0722 * c(accent.b());
    if luma < 0.6 {
        Color32::WHITE
    } else {
        Color32::from_rgb(22, 22, 26)
    }
}

/// `a` to `b` by `t`, channel by channel.
pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgba_premultiplied(
        f(a.r(), b.r()),
        f(a.g(), b.g()),
        f(a.b(), b.b()),
        f(a.a(), b.a()),
    )
}

fn visuals(p: &Palette) -> Visuals {
    let mut v = if p.dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = p.popup;
    v.extreme_bg_color = p.control;
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.accent;
    v.selection.bg_fill = p.accent;
    v.selection.stroke = Stroke::new(1.0, p.on_accent);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    v.window_stroke = Stroke::new(1.0, p.hairline);
    let radius = CornerRadius::same(6);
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
        w.bg_stroke = Stroke::NONE;
        w.fg_stroke = Stroke::new(1.5, p.text);
        w.corner_radius = radius;
        w.expansion = 0.0;
    }
    v
}

/// The glass app's visuals for the accent in use: the accent reaches egui's own selection and link colours.
pub fn install_glass(ctx: &egui::Context, accent: Color32, highlights: bool) {
    ctx.set_visuals_of(
        Theme::Dark,
        visuals(&glass_palette(0.0, accent, highlights)),
    );
    ctx.set_visuals_of(
        Theme::Light,
        visuals(&glass_palette(1.0, accent, highlights)),
    );
}

/// Installs both schemes of `flavor`. `ctx.set_theme` then picks one.
pub fn install(ctx: &egui::Context, flavor: Flavor) {
    ctx.set_visuals_of(Theme::Dark, visuals(&palette_for(flavor, true)));
    ctx.set_visuals_of(Theme::Light, visuals(&palette_for(flavor, false)));
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
        s.spacing.button_padding = egui::vec2(12.0, 5.0);
        s.spacing.interact_size.y = 26.0;
        s.spacing.slider_width = 160.0;
        s.spacing.combo_height = 360.0;
        // The page's scroll bar is our own (`ui::scrollbar`); egui's top and bottom fades would tint the glass.
        s.spacing.scroll.fade.strength = 0.0;
        for (style, size) in [
            (TextStyle::Body, 13.0),
            (TextStyle::Button, 13.0),
            (TextStyle::Small, 11.5),
            (TextStyle::Heading, 20.0),
        ] {
            s.text_styles.insert(style, regular(size));
        }
        s.text_styles
            .insert(TextStyle::Monospace, FontId::monospace(12.5));
    });
    ctx.set_fonts(fonts(UI_FONT));
}

/// egui's own fonts with `choice` first for the three weights, and Segoe UI Symbol as a fallback for arrows and marks
/// when Windows has it. A missing Windows file leaves egui's font for that weight.
fn fonts(choice: UiFont) -> FontDefinitions {
    let mut defs = FontDefinitions::default();
    let bundled = |defs: &mut FontDefinitions, name: &str, bytes: &'static [u8]| {
        defs.font_data
            .insert(name.to_string(), Arc::new(FontData::from_static(bytes)));
        true
    };
    let windir = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("windir"))
        .unwrap_or_else(|| "C:\\Windows".into());
    let folder = std::path::Path::new(&windir).join("Fonts");
    let load = |defs: &mut FontDefinitions, name: &str, file: &str| -> bool {
        match std::fs::read(folder.join(file)) {
            Ok(bytes) => {
                defs.font_data
                    .insert(name.to_string(), Arc::new(FontData::from_owned(bytes)));
                true
            }
            Err(e) => {
                log::info!("font {file}: {e}");
                false
            }
        }
    };
    // Regular, semibold, bold: the font name of each, `None` when the file is missing.
    let names = ["ui-regular", "ui-semibold", "ui-bold"];
    let ok: [bool; 3] = match choice {
        UiFont::SegoeUi => [
            load(&mut defs, names[0], "segoeui.ttf"),
            load(&mut defs, names[1], "seguisb.ttf"),
            load(&mut defs, names[2], "segoeuib.ttf"),
        ],
        UiFont::JetBrainsMono => {
            let f = dbb_win::text::FONT_FILES;
            [
                bundled(&mut defs, names[0], f[0]),
                bundled(&mut defs, names[1], f[1]),
                bundled(&mut defs, names[2], f[2]),
            ]
        }
    };
    let symbols = load(&mut defs, "segoe-symbols", "seguisym.ttf");
    let fallback = defs
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let with_fallback = |first: Option<&str>| {
        let mut list: Vec<String> = first.map(str::to_string).into_iter().collect();
        list.extend(fallback.iter().cloned());
        if symbols {
            list.push("segoe-symbols".to_string());
        }
        list
    };
    // A weight whose file is missing takes the regular one, else egui's own font.
    let regular_name = ok[0].then_some(names[0]);
    defs.families
        .insert(FontFamily::Proportional, with_fallback(regular_name));
    defs.families.insert(
        FontFamily::Name("ui-semibold".into()),
        with_fallback(if ok[1] { Some(names[1]) } else { regular_name }),
    );
    defs.families.insert(
        FontFamily::Name("ui-bold".into()),
        with_fallback(if ok[2] { Some(names[2]) } else { regular_name }),
    );
    defs
}

#[cfg(test)]
mod tests;
