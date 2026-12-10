//! The stats item's part of a bar's content: its labels and values, and the small bars of a graph segment.

use dbb_glass::Fill;
use dbb_win::glyph::Glyph;

use super::paint::{
    glyph_colours, glyph_quads, glyph_quads_at, paint_label, rect_f, Colours, GlyphBox,
};
use super::{
    GlyphPx, IMAGE_BLUETOOTH, IMAGE_STATS_GLYPH, MAX_SPARKS, MAX_STATS_TEXTS, QUAD_BLUETOOTH,
    QUAD_BLUETOOTH_SHADOW, QUAD_SPARK, QUAD_STATS_DIVIDER, QUAD_STATS_GLYPH, TEXT_STATS, Z_CONTENT,
};
use crate::bar::Rect;
use crate::glass_window::{GlassWindow, QuadSpec};
use crate::top_bar::compose::{
    Frame, Label, SparkBox, StatsPlaced, DIVIDER_OPACITY, MAX_STAT_GLYPHS, SPARK_BARS,
};

/// The Bluetooth rune: a drawing per state (off, on, connected), so another one is rasterised again even at the same size, as
/// the network glyph is.
pub(super) fn paint_bluetooth(
    glass: &mut GlassWindow,
    frame: &Frame,
    glyphs: &mut GlyphPx,
    colours: Colours,
) {
    let (colour, shadow) = glyph_colours(colours);
    let radio = frame.bluetooth.map(|(_, g)| g);
    if glyphs.bluetooth_glyph != radio {
        glyphs.bluetooth = 0;
        glyphs.bluetooth_glyph = radio;
    }
    let (which, rect) = frame
        .bluetooth
        .map_or((Glyph::Bluetooth, None), |(rect, g)| (g, Some(rect)));
    glyph_quads(
        glass,
        which,
        rect,
        (IMAGE_BLUETOOTH, QUAD_BLUETOOTH, QUAD_BLUETOOTH_SHADOW),
        &mut glyphs.bluetooth,
        colour,
        shadow,
    );
}

/// How much of the text colour the graph bars take: a little less than the text, so a graph reads as a picture.
const SPARK_OPACITY: f32 = 0.85;

/// The opacity to draw the dimmed parts of the item with (the temperature, its thermometer and the divider): in high contrast
/// they are solid, a dimmed ink there falls below the contrast the theme promises.
pub(super) fn ink_opacity(declared: f32, high_contrast: bool) -> f32 {
    if high_contrast {
        1.0
    } else {
        declared
    }
}

/// What a glyph slot does in a paint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SlotWork {
    /// Nothing is drawn there: quads and image go.
    Clear,
    /// The image it holds is the one to draw, at the size to draw it.
    Keep,
    /// Another drawing, or another size: the image is rasterised again.
    Rasterise,
}

/// What a glyph slot does: `held` is the drawing and the size (in pixels, `0`: none) its image holds, `now` the drawing and
/// the size the frame wants (`None`: no glyph). A value that changed does not come here at all: only the drawing and the size
/// decide, so the CPU switched off (the memory stick takes the first slot at the same size) is re-rasterised, a new reading
/// is not.
pub(super) fn slot_work(held: (Option<Glyph>, u32), now: Option<(Glyph, u32)>) -> SlotWork {
    match now {
        None => SlotWork::Clear,
        Some((glyph, px)) if held == (Some(glyph), px) => SlotWork::Keep,
        Some(_) => SlotWork::Rasterise,
    }
}

/// The divider's quad: a thin solid line of the ink, at [`DIVIDER_OPACITY`] (solid in high contrast). `None`: no divider, the
/// quad goes.
pub(super) fn divider_quad(
    rect: Option<Rect>,
    colour: [f32; 4],
    high_contrast: bool,
) -> Option<QuadSpec> {
    rect.map(|rect| QuadSpec {
        z: Z_CONTENT,
        rect: rect_f(rect),
        radius: 0.0,
        fill: Fill::Solid(colour),
        image: None,
        opacity: ink_opacity(DIVIDER_OPACITY, high_contrast),
    })
}

/// The stats item's texts (slots `TEXT_STATS` and up, in the order of the frame), glyphs, divider and graph bars (quads
/// `QUAD_SPARK` and up). Every slot the frame leaves unused is cleared, so a segment that went (the style changed, a value was
/// switched off) leaves nothing behind. In high contrast (`high_contrast`) the dimmed parts are solid.
pub(super) fn paint_stats(
    glass: &mut GlassWindow,
    frame: &Frame,
    glyphs: &mut GlyphPx,
    colours: Colours,
    high_contrast: bool,
) {
    let placed = frame.stats.as_ref();
    if let Some(p) = placed {
        debug_assert!(p.texts.len() <= MAX_STATS_TEXTS, "{} texts", p.texts.len());
        debug_assert!(
            p.glyphs.len() <= MAX_STAT_GLYPHS,
            "{} glyphs",
            p.glyphs.len()
        );
    }
    for n in 0..MAX_STATS_TEXTS {
        let solid;
        let mut label = placed.and_then(|p| p.texts.get(n));
        if let Some(l) = label.filter(|l| ink_opacity(l.opacity, high_contrast) != l.opacity) {
            solid = Label {
                opacity: 1.0,
                ..l.clone()
            };
            label = Some(&solid);
        }
        paint_label(glass, TEXT_STATS + n, label, colours);
    }
    paint_stats_glyphs(glass, placed, glyphs, colours, high_contrast);
    let colour = colours.0;
    for g in 0..MAX_SPARKS {
        let spark = placed.and_then(|p| p.sparks.get(g));
        for i in 0..SPARK_BARS {
            let slot = QUAD_SPARK + g * SPARK_BARS + i;
            match spark {
                Some(s) => glass.set_quad(
                    slot,
                    QuadSpec {
                        z: Z_CONTENT,
                        rect: rect_f(bar_rect(s, i)),
                        radius: 0.0,
                        fill: Fill::Solid(colour),
                        image: None,
                        opacity: SPARK_OPACITY,
                    },
                ),
                None => glass.clear_quad(slot),
            }
        }
    }
}

/// The item's glyphs (a drawing per kind: a slot that now holds another glyph is rasterised again even at the same size, see
/// [`slot_work`]) and the divider, a thin quad at [`DIVIDER_OPACITY`] of the ink.
fn paint_stats_glyphs(
    glass: &mut GlassWindow,
    placed: Option<&StatsPlaced>,
    glyphs: &mut GlyphPx,
    colours: Colours,
    high_contrast: bool,
) {
    let (colour, shadow) = glyph_colours(colours);
    for n in 0..MAX_STAT_GLYPHS {
        let item = placed.and_then(|p| p.glyphs.get(n));
        let place = item.map(|s| GlyphBox {
            opacity: ink_opacity(s.opacity, high_contrast),
            ..GlyphBox::of(s.rect)
        });
        let held = (glyphs.stats_glyph[n], glyphs.stats[n]);
        let now = item.zip(place).map(|(s, b)| (s.glyph, b.px));
        if slot_work(held, now) == SlotWork::Rasterise {
            glyphs.stats[n] = 0;
        }
        glyphs.stats_glyph[n] = item.map(|s| s.glyph);
        glyph_quads_at(
            glass,
            item.map_or(Glyph::StatCpu, |s| s.glyph),
            place,
            (
                IMAGE_STATS_GLYPH + n,
                QUAD_STATS_GLYPH + 2 * n,
                QUAD_STATS_GLYPH + 2 * n + 1,
            ),
            &mut glyphs.stats[n],
            colour,
            shadow,
        );
    }
    match divider_quad(placed.and_then(|p| p.divider), colours.0, high_contrast) {
        Some(spec) => glass.set_quad(QUAD_STATS_DIVIDER, spec),
        None => glass.clear_quad(QUAD_STATS_DIVIDER),
    }
}

/// Bar `i` of a graph: as high as its value's share of the box (at least one pixel, so an empty graph is still a row), standing
/// on the box's bottom edge.
pub(super) fn bar_rect(s: &SparkBox, i: usize) -> crate::bar::Rect {
    let h = s.rect.height().max(1);
    let share = i32::from(s.bars[i].min(100));
    let height = (h * share / 100).max(1);
    let left = s.rect.left + i as i32 * (s.bar_w + s.gap);
    crate::bar::Rect {
        left,
        top: s.rect.bottom - height,
        right: left + s.bar_w,
        bottom: s.rect.bottom,
    }
}
