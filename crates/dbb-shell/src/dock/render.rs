//! Drawing the dock (docs/shell-design.md 5.2, 6.1): one frame of [`layout::Frame`] into the `GlassWindow` model. Only
//! numbers are set here (rectangles, colours); the window draws what changed in its next `draw`, and rasterises text
//! only when a label's text changes.
//!
//! Slots: image `i` and quad `i` are item `i`'s icon; the running indicator is quad `SLOT_INDICATOR + i`; the divider
//! is quad `SLOT_DIVIDER + i`; the name label is text slot `LABEL_SLOT`. Content sits at z 100 and up, above the glass.

use dbb_glass::{Fill, RectF};
use dbb_win::text::{self, Shadow, TextStyle};

use super::items::Slot;
use super::layout::{Frame, Params};
use crate::bar::scale;
use crate::glass_window::{GlassWindow, QuadSpec, TextSpec};

pub const SLOT_INDICATOR: usize = 1000;
pub const SLOT_DIVIDER: usize = 2000;
pub const LABEL_SLOT: usize = 0;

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
/// The label's text size (px at 100 %) and its gap above the icon.
const LABEL_PX: i32 = 13;
const LABEL_GAP: i32 = 4;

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
        Ink { rgb: [0.07, 0.07, 0.09], shadow: [1.0, 1.0, 1.0, 0.5] }
    } else {
        Ink { rgb: [0.97, 0.97, 0.98], shadow: [0.0, 0.0, 0.0, 0.6] }
    }
}

fn colour(rgb: [f32; 3], a: f32) -> Fill {
    Fill::Solid([rgb[0], rgb[1], rgb[2], a])
}

/// The indicator under an icon centred at window x `cx`: 18 × 3 px, 30 px for the foreground app.
pub fn indicator_rect(p: &Params, glass_top: f32, cx: f32, foreground: bool) -> RectF {
    let w = if foreground { p.indicator_w_fg } else { p.indicator_w };
    RectF { x: cx - w / 2.0, y: glass_top + p.indicator_top(), w, h: p.indicator_h }
}

/// The indicator's colour: orange for attention, opaque for the foreground app, dimmer for the others.
pub fn indicator_fill(ink: &Ink, foreground: bool, attention: bool) -> Fill {
    if attention {
        Fill::Solid(ORANGE)
    } else {
        colour(ink.rgb, if foreground { 1.0 } else { RUNNING_ALPHA })
    }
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
            Slot::Divider => {
                g.clear_quad(i);
                g.clear_quad(SLOT_INDICATOR + i);
                g.clear_image(i);
                g.set_quad(
                    SLOT_DIVIDER + i,
                    QuadSpec { z: Z_ICON, rect: r, radius: 0.0, fill: colour(ink.rgb, DIVIDER_ALPHA), image: None, opacity: 1.0 },
                );
            }
            Slot::Item(item) => {
                g.clear_quad(SLOT_DIVIDER + i);
                let z = if d.raised == Some(i) { Z_RAISED } else { Z_ICON };
                let quad = if d.has_image.get(i).copied().unwrap_or(false) {
                    QuadSpec { z, rect: r, radius: 0.0, fill: Fill::Solid([1.0; 4]), image: Some(i), opacity: 1.0 }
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
                if item.running() {
                    // Under the icon's slot, not under the raised icon: the bar stays on the glass.
                    let cx = d.frame.slots.left[i] + d.frame.slots.width[i] / 2.0;
                    let rect = indicator_rect(d.params, d.frame.glass.y, cx, item.foreground());
                    g.set_quad(
                        SLOT_INDICATOR + i,
                        QuadSpec {
                            z: Z_INDICATOR,
                            rect,
                            radius: d.params.indicator_h / 2.0,
                            fill: indicator_fill(&ink, item.foreground(), item.attention()),
                            image: None,
                            opacity: 1.0,
                        },
                    );
                } else {
                    g.clear_quad(SLOT_INDICATOR + i);
                }
            }
        }
    }
    for i in d.slots.len()..d.previous {
        g.clear_quad(i);
        g.clear_quad(SLOT_INDICATOR + i);
        g.clear_quad(SLOT_DIVIDER + i);
        g.clear_image(i);
    }
}

/// The label's smallest text size: below it the glyphs are not readable, whatever `ui.scale` says.
pub const MIN_LABEL_PX: i32 = 11;

/// The style of the name label at `dpi`: regular with a soft shadow, never smaller than [`MIN_LABEL_PX`].
pub fn label_style(dpi: u32) -> TextStyle {
    TextStyle::regular(scale(LABEL_PX, dpi).max(MIN_LABEL_PX) as u32).with_shadow(Shadow { offset: [0, 1], blur: scale(3, dpi) as u32 })
}

/// Room the window needs above the icons for a label of the real text height at `dpi`: its image plus the gap to the
/// icon (0 when the text cannot be measured).
pub fn label_zone_min(dpi: u32) -> i32 {
    label_size("Ag", label_style(dpi)).map_or(0, |s| s[1] as i32 + scale(LABEL_GAP, dpi))
}

/// The size of the label's text image, `None` when the text cannot be measured (empty text, no font).
pub fn label_size(name: &str, style: TextStyle) -> Option<[f32; 2]> {
    text::measure(name, style).ok().map(|m| [m.size[0] as f32, m.size[1] as f32])
}

/// Top-left of a label of `size` centred above `icon`, kept inside the window (`margin` from its sides).
pub fn label_origin(icon: RectF, size: [f32; 2], dpi: u32, window_w: f32, margin: f32) -> [f32; 2] {
    let x = icon.x + icon.w / 2.0 - size[0] / 2.0;
    let x = x.min(window_w - margin - size[0]).max(margin);
    [x.round(), (icon.y - scale(LABEL_GAP, dpi) as f32 - size[1]).round()]
}

/// Shows `name` at `origin` (the text is rasterised again only when `name` or `style` changed).
pub fn set_label(g: &mut GlassWindow, name: &str, style: TextStyle, origin: [f32; 2], scheme: f32) {
    let ink = ink(scheme);
    let spec = TextSpec {
        text: name,
        style,
        origin,
        colour: [ink.rgb[0], ink.rgb[1], ink.rgb[2], 0.96],
        z: Z_LABEL,
        opacity: 1.0,
        shadow_colour: ink.shadow,
    };
    if let Err(e) = g.set_text(LABEL_SLOT, &spec) {
        log::debug!("dock label {name:?}: {e:?}");
    }
}

pub fn clear_label(g: &mut GlassWindow) {
    g.clear_text(LABEL_SLOT);
}

#[cfg(test)]
mod tests {
    use super::*;
    use dbb_config::Dock;

    fn params() -> Params {
        Params::new(&Dock::default(), 96)
    }

    #[test]
    fn the_ink_follows_the_scheme() {
        assert!(ink(1.0).rgb[0] < 0.2 && ink(0.0).rgb[0] > 0.9);
        assert_eq!(ink(0.5), ink(1.0));
        assert!(ink(1.0).shadow[0] == 1.0 && ink(0.0).shadow[0] == 0.0, "the shadow is the opposite of the text");
    }

    #[test]
    fn the_indicator_is_18_by_3_eight_px_under_the_icon_and_30_wide_in_front() {
        let p = params();
        let r = indicator_rect(&p, 100.0, 200.0, false);
        assert_eq!((r.w, r.h, r.x + r.w / 2.0), (18.0, 3.0, 200.0));
        // Icon bottom at glass_top + 62; 8 px gap; the bar starts at +70.
        assert_eq!(r.y, 170.0);
        let f = indicator_rect(&p, 100.0, 200.0, true);
        assert_eq!((f.w, f.x + f.w / 2.0, f.y), (30.0, 200.0, 170.0));
    }

    #[test]
    fn the_indicator_colour_is_orange_for_attention_opaque_in_front_dim_otherwise() {
        let i = ink(1.0);
        assert_eq!(indicator_fill(&i, false, true), Fill::Solid(ORANGE));
        assert_eq!(indicator_fill(&i, true, false), Fill::Solid([0.07, 0.07, 0.09, 1.0]));
        assert_eq!(indicator_fill(&i, false, false), Fill::Solid([0.07, 0.07, 0.09, RUNNING_ALPHA]));
    }

    #[test]
    fn the_label_is_centred_above_the_icon_and_kept_in_the_window() {
        let icon = RectF { x: 200.0, y: 100.0, w: 56.0, h: 56.0 };
        let o = label_origin(icon, [80.0, 20.0], 96, 600.0, 9.0);
        assert_eq!(o, [188.0, 76.0], "centre 228, 80 wide, 4 px above the icon");
        let left = label_origin(RectF { x: 12.0, ..icon }, [80.0, 20.0], 96, 600.0, 9.0);
        assert_eq!(left[0], 9.0);
        let right = label_origin(RectF { x: 560.0, ..icon }, [80.0, 20.0], 96, 600.0, 9.0);
        assert_eq!(right[0], 600.0 - 9.0 - 80.0);
    }

    #[test]
    fn the_label_style_scales_with_the_monitor() {
        assert_eq!(label_style(96).px, 13);
        assert_eq!(label_style(192).px, 26);
        // `ui.scale` 0.75 and below: 13 px would be 10 or less, the floor is 11.
        assert_eq!([label_style(72).px, label_style(48).px], [11, 11]);
        assert_eq!(label_style(96).weight, dbb_win::text::Weight::Regular);
        // The zone above the icons holds the label of the real height, floor included.
        assert!(label_zone_min(72) >= label_size("Ag", label_style(72)).unwrap()[1] as i32);
        assert!(label_style(96).shadow.is_some());
    }

    /// GDI is there on every Windows machine that builds this.
    #[test]
    fn a_label_is_measured() {
        let s = label_size("Notepad", label_style(96)).unwrap();
        assert!(s[0] > 20.0 && s[1] > 8.0);
        assert!(label_size("", label_style(96)).is_none());
    }
}
