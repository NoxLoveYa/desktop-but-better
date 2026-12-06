//! Drawing the dock (docs/shell-design.md 5.2, 6.1): one frame of [`layout::Frame`] into the `GlassWindow` model. Only
//! numbers are set here (rectangles, colours); the window draws what changed in its next `draw`, and rasterises text
//! only when a label's text changes.
//!
//! Slots: image `i` and quad `i` are item `i`'s icon; the running indicator is quad `SLOT_INDICATOR + i`; the divider
//! is quad `SLOT_DIVIDER + i`; the name label is text slot `LABEL_SLOT`. Content sits at z 100 and up, above the glass.
//! The dock's strip is glass piece 0; the label's pill is glass piece `LABEL_PIECE` (its own DWM sprite and overlay, in
//! the same window and the same `draw`), present only while a pill label shows.

use dbb_config::{
    Accent, AccentColor, Dock, IndicatorColor, IndicatorStyle, LabelStyle, LabelWeight,
};
use dbb_glass::{Fill, RectF};
use dbb_win::text::{self, Shadow, TextStyle, Weight};

use super::items::{Item, Slot};
use super::layout::{Frame, Params};
use crate::bar::scale;
use crate::glass_window::{GlassWindow, QuadSpec, TextSpec};

pub const SLOT_INDICATOR: usize = 1000;
pub const SLOT_DIVIDER: usize = 2000;
pub const LABEL_SLOT: usize = 0;
/// The label's pill is glass piece 1 (piece 0 is the dock's strip).
pub const LABEL_PIECE: usize = 1;

const Z_ICON: i32 = 100;
const Z_INDICATOR: i32 = 101;
/// The icon being dragged, above its neighbours and their indicators.
const Z_RAISED: i32 = 102;
const Z_LABEL: i32 = 130;

/// The indicator of an app that wants attention (`HSHELL_FLASH`).
pub const ORANGE: [f32; 4] = [1.0, 0.58, 0.05, 1.0];
/// Alpha of the indicator of a running app that is not in front (the foreground one is opaque).
const RUNNING_ALPHA: f32 = 0.55;
const DIVIDER_ALPHA: f32 = 0.28;
const PLACEHOLDER_ALPHA: f32 = 0.16;
/// The glass pill behind the label: its padding around the text image (px at 100 %).
const PILL_PAD_X: i32 = 6;
const PILL_PAD_Y: i32 = 2;

/// Text, indicator and divider colours: near-black on a light scheme, near-white on a dark one (12a).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ink {
    pub rgb: [f32; 3],
    /// The label's shadow: the opposite of the text, so it reads on any wallpaper.
    pub shadow: [f32; 4],
}

/// `scheme`: 0 dark .. 1 light (`Look::scheme`).
pub fn ink(scheme: f32) -> Ink {
    if scheme >= 0.5 {
        Ink {
            rgb: [0.07, 0.07, 0.09],
            shadow: [1.0, 1.0, 1.0, 0.5],
        }
    } else {
        Ink {
            rgb: [0.97, 0.97, 0.98],
            shadow: [0.0, 0.0, 0.0, 0.6],
        }
    }
}

fn colour(rgb: [f32; 3], a: f32) -> Fill {
    Fill::Solid([rgb[0], rgb[1], rgb[2], a])
}

/// The indicator under an icon centred at window x `cx` (`dock.indicator_style`): the bar is 18 × 3 px, 30 px for the
/// foreground app; the dot is a circle of one size for every app, centred where the bar would be; `none` has no
/// area (the draw loop draws nothing).
pub fn indicator_rect(p: &Params, glass_top: f32, cx: f32, foreground: bool) -> RectF {
    let (top, bar_h) = (glass_top + p.indicator_top(), p.indicator_h);
    match p.indicator_style {
        IndicatorStyle::Bar => {
            let w = if foreground {
                p.indicator_w_fg
            } else {
                p.indicator_w
            };
            RectF {
                x: cx - w / 2.0,
                y: top,
                w,
                h: bar_h,
            }
        }
        IndicatorStyle::Dot => {
            let d = p.indicator_dot;
            RectF {
                x: cx - d / 2.0,
                y: top + (bar_h - d) / 2.0,
                w: d,
                h: d,
            }
        }
        IndicatorStyle::None => RectF {
            x: cx,
            y: top + bar_h / 2.0,
            w: 0.0,
            h: 0.0,
        },
    }
}

/// The indicator's colour in the ink: orange for attention, opaque for the foreground app, dimmer for the others.
#[cfg(test)]
pub fn indicator_fill(ink: &Ink, foreground: bool, attention: bool) -> Fill {
    indicator_fill_with(ink, None, foreground, attention)
}

/// [`indicator_fill`] with the colour `accent` instead of the ink (`dock.indicator_color = accent`). Attention stays
/// orange.
pub fn indicator_fill_with(
    ink: &Ink,
    accent: Option<[f32; 3]>,
    foreground: bool,
    attention: bool,
) -> Fill {
    if attention {
        Fill::Solid(ORANGE)
    } else {
        colour(
            accent.unwrap_or(ink.rgb),
            if foreground { 1.0 } else { RUNNING_ALPHA },
        )
    }
}

/// The accent colour today's popovers use (#3D7BFF).
pub const DEFAULT_ACCENT: [f32; 3] = [0x3d as f32 / 255.0, 0x7b as f32 / 255.0, 1.0];

/// `accent.color` as straight RGB. `default` and `#rrggbb` only.
// TODO(P3b): `system` is the Windows accent colour (`SystemSnapshot::accent`) once `accent.rs` resolves it.
pub fn accent_rgb(a: &Accent) -> [f32; 3] {
    match a.color {
        AccentColor::Rgb(c) => c.map(|v| v as f32 / 255.0),
        AccentColor::Default | AccentColor::System => DEFAULT_ACCENT,
    }
}

/// The colour of the indicators for `dock.indicator_color`: `Some(accent)` when it is `accent`, `None` for the ink.
/// High contrast keeps the ink (the accent may not read against the system colours).
pub fn indicator_accent(
    d: &Dock,
    accent: [f32; 3],
    paint: crate::glass_window::Paint,
) -> Option<[f32; 3]> {
    let hc = matches!(paint, crate::glass_window::Paint::HighContrast(_));
    (d.indicator_color == IndicatorColor::Accent && !hc).then_some(accent)
}

/// The Start item's Windows glyph is this percentage of the item's icon square, centred in it.
const START_GLYPH_PCT: u32 = 60;

/// The square the Windows glyph of the Start item fills inside its icon-sized tile at `r`.
pub fn start_glyph_rect(r: RectF) -> RectF {
    let k = START_GLYPH_PCT as f32 / 100.0;
    let (w, h) = (r.w * k, r.h * k);
    RectF {
        x: r.x + (r.w - w) / 2.0,
        y: r.y + (r.h - h) / 2.0,
        w,
        h,
    }
}

/// The pixel size to rasterise the Windows glyph at for an icon asked at `icon_px` (the largest an icon gets drawn).
pub fn start_glyph_px(icon_px: u32) -> u32 {
    (icon_px * START_GLYPH_PCT).div_ceil(100).max(1)
}

/// What one frame draws.
pub struct Drawing<'a> {
    pub frame: &'a Frame,
    pub slots: &'a [Slot],
    pub params: &'a Params,
    /// Corner radius of the glass.
    pub radius: f32,
    /// Per slot: the icon's image is in the window (`set_image(i, ...)`); otherwise a placeholder is drawn.
    pub has_image: &'a [bool],
    pub scheme: f32,
    /// The colour of the running indicators when it is not the ink ([`indicator_accent`]).
    pub accent: Option<[f32; 3]>,
    /// How many slots the previous frame had, so the quads of slots that went are cleared.
    pub previous: usize,
    /// The slot of the icon being dragged: drawn above the others.
    pub raised: Option<usize>,
}

/// Sets the glass, the icons, the indicators and the divider of `d`. The window draws them on its next `draw`.
pub fn draw(g: &mut GlassWindow, d: &Drawing) {
    let ink = ink(d.scheme);
    g.set_glass(0, d.frame.glass, d.radius);
    for (i, slot) in d.slots.iter().enumerate() {
        let r = d.frame.rects[i];
        match slot {
            Slot::Divider => draw_divider(g, i, r, &ink),
            Slot::Item(item) => draw_item(g, d, i, r, item, &ink),
        }
    }
    for i in d.slots.len()..d.previous {
        g.clear_quad(i);
        g.clear_quad(SLOT_INDICATOR + i);
        g.clear_quad(SLOT_DIVIDER + i);
        g.clear_image(i);
    }
}

/// The divider of slot `i`.
fn draw_divider(g: &mut GlassWindow, i: usize, r: RectF, ink: &Ink) {
    g.clear_quad(i);
    g.clear_quad(SLOT_INDICATOR + i);
    g.clear_image(i);
    g.set_quad(
        SLOT_DIVIDER + i,
        QuadSpec {
            z: Z_ICON,
            rect: r,
            radius: 0.0,
            fill: colour(ink.rgb, DIVIDER_ALPHA),
            image: None,
            opacity: 1.0,
        },
    );
}

/// The icon of slot `i` and its running indicator.
fn draw_item(g: &mut GlassWindow, d: &Drawing, i: usize, r: RectF, item: &Item, ink: &Ink) {
    g.clear_quad(SLOT_DIVIDER + i);
    let z = if d.raised == Some(i) {
        Z_RAISED
    } else {
        Z_ICON
    };
    let quad = if d.has_image.get(i).copied().unwrap_or(false) && item.start {
        // The glyph is white with its coverage as alpha: the ink tints it, as in the top bar.
        QuadSpec {
            z,
            rect: start_glyph_rect(r),
            radius: 0.0,
            fill: colour(ink.rgb, 1.0),
            image: Some(i),
            opacity: 1.0,
        }
    } else if d.has_image.get(i).copied().unwrap_or(false) {
        QuadSpec {
            z,
            rect: r,
            radius: 0.0,
            fill: Fill::Solid([1.0; 4]),
            image: Some(i),
            opacity: 1.0,
        }
    } else {
        QuadSpec {
            z,
            rect: r,
            radius: r.w * 0.22,
            fill: colour(ink.rgb, PLACEHOLDER_ALPHA),
            image: None,
            opacity: 1.0,
        }
    };
    g.set_quad(i, quad);
    match indicator_quad(d, i, item, ink) {
        Some(q) => g.set_quad(SLOT_INDICATOR + i, q),
        None => g.clear_quad(SLOT_INDICATOR + i),
    }
}

/// The running indicator of slot `i`, `None` when the app is not running or the style is `none`.
fn indicator_quad(d: &Drawing, i: usize, item: &Item, ink: &Ink) -> Option<QuadSpec> {
    if !item.running() || d.params.indicator_style == IndicatorStyle::None {
        return None;
    }
    // Under the icon's slot, not under the raised icon: the bar stays on the glass.
    let cx = d.frame.slots.left[i] + d.frame.slots.width[i] / 2.0;
    let rect = indicator_rect(d.params, d.frame.glass.y, cx, item.foreground());
    Some(QuadSpec {
        z: Z_INDICATOR,
        rect,
        radius: rect.h / 2.0,
        fill: indicator_fill_with(ink, d.accent, item.foreground(), item.attention()),
        image: None,
        opacity: 1.0,
    })
}

/// The label's smallest text size: below it the glyphs are not readable, whatever `ui.scale` says.
pub const MIN_LABEL_PX: i32 = 11;

/// How the name label looks at one `dpi`, from the `dock.label_*` settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LabelLook {
    /// The text: size (never below [`MIN_LABEL_PX`]), weight and the optional shadow.
    pub style: TextStyle,
    /// A translucent pill behind the text.
    pub pill: bool,
    /// Space between the text image and the pill's edge (zero without the pill), x and y.
    pub pad: [f32; 2],
    /// Gap between the label (pill included) and the icon.
    pub gap: f32,
}

fn text_weight(w: LabelWeight) -> Weight {
    match w {
        LabelWeight::Regular => Weight::Regular,
        LabelWeight::Semibold => Weight::Semibold,
        LabelWeight::Bold => Weight::Bold,
    }
}

/// The label of `d` at `dpi` (which already carries `dock.scale`): the size and the gap are pixels at 100 %.
pub fn label_look(d: &Dock, dpi: u32) -> LabelLook {
    let mut style = TextStyle::new(
        scale(d.label_px as i32, dpi).max(MIN_LABEL_PX) as u32,
        text_weight(d.label_weight),
    );
    if d.label_shadow {
        style = style.with_shadow(Shadow {
            offset: [0, 1],
            blur: scale(3, dpi) as u32,
        });
    }
    let pill = d.label_style == LabelStyle::Pill;
    let pad = if pill {
        [scale(PILL_PAD_X, dpi) as f32, scale(PILL_PAD_Y, dpi) as f32]
    } else {
        [0.0, 0.0]
    };
    LabelLook {
        style,
        pill,
        pad,
        gap: scale(d.label_offset_px as i32, dpi) as f32,
    }
}

/// Room the window needs above the icons for a label of the real text height: its image, the pill's padding and the
/// gap to the icon (0 when the text cannot be measured).
pub fn label_zone_min(look: &LabelLook) -> i32 {
    label_size("Ag", look.style).map_or(0, |s| (s[1] + 2.0 * look.pad[1] + look.gap).ceil() as i32)
}

/// The size of the label's text image, `None` when the text cannot be measured (empty text, no font).
pub fn label_size(name: &str, style: TextStyle) -> Option<[f32; 2]> {
    text::measure(name, style)
        .ok()
        .map(|m| [m.size[0] as f32, m.size[1] as f32])
}

/// Top-left of the text of a label of `size` centred above `icon`, kept inside the window (`margin` from its sides, the
/// pill included).
pub fn label_origin(
    icon: RectF,
    size: [f32; 2],
    look: &LabelLook,
    window_w: f32,
    margin: f32,
) -> [f32; 2] {
    let x = icon.x + icon.w / 2.0 - size[0] / 2.0;
    let x = x
        .min(window_w - margin - size[0] - look.pad[0])
        .max(margin + look.pad[0]);
    [
        x.round(),
        (icon.y - look.gap - look.pad[1] - size[1]).round(),
    ]
}

/// The pill behind a text image at `origin` of `size`.
pub fn pill_rect(origin: [f32; 2], size: [f32; 2], pad: [f32; 2]) -> RectF {
    RectF {
        x: origin[0] - pad[0],
        y: origin[1] - pad[1],
        w: size[0] + 2.0 * pad[0],
        h: size[1] + 2.0 * pad[1],
    }
}

/// Shows `name` at `origin` (the text is rasterised again only when `name` or the text style changed). A pill is real
/// glass (DWM backdrop blur plus our overlay, the look of the dock), made in the same `draw` as the text and the strip.
pub fn set_label(
    g: &mut GlassWindow,
    name: &str,
    look: &LabelLook,
    origin: [f32; 2],
    size: [f32; 2],
    scheme: f32,
) {
    let ink = ink(scheme);
    let spec = TextSpec {
        text: name,
        style: look.style,
        origin,
        colour: [ink.rgb[0], ink.rgb[1], ink.rgb[2], 0.96],
        z: Z_LABEL,
        opacity: 1.0,
        shadow_colour: ink.shadow,
    };
    if let Err(e) = g.set_text(LABEL_SLOT, &spec) {
        log::debug!("dock label {name:?}: {e:?}");
    }
    if look.pill {
        let rect = pill_rect(origin, size, look.pad);
        g.set_glass(LABEL_PIECE, rect, rect.h / 2.0);
    } else {
        g.truncate_glass(LABEL_PIECE);
    }
}

pub fn clear_label(g: &mut GlassWindow) {
    g.clear_text(LABEL_SLOT);
    g.truncate_glass(LABEL_PIECE);
}

#[cfg(test)]
mod tests;
