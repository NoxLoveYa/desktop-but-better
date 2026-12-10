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
use crate::glass_window::{GlassWindow, QuadSpec};
use crate::top_bar::compose::{
    Frame, SparkBox, StatsPlaced, DIVIDER_OPACITY, MAX_STAT_GLYPHS, SPARK_BARS,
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

/// The stats item's texts (slots `TEXT_STATS` and up, in the order of the frame), glyphs, divider and graph bars (quads
/// `QUAD_SPARK` and up). Every slot the frame leaves unused is cleared, so a segment that went (the style changed, a value was
/// switched off) leaves nothing behind.
pub(super) fn paint_stats(
    glass: &mut GlassWindow,
    frame: &Frame,
    glyphs: &mut GlyphPx,
    colours: Colours,
) {
    let placed = frame.stats.as_ref();
    for n in 0..MAX_STATS_TEXTS {
        let label = placed.and_then(|p| p.texts.get(n));
        paint_label(glass, TEXT_STATS + n, label, colours);
    }
    paint_stats_glyphs(glass, placed, glyphs, colours);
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

/// The item's glyphs (a drawing per kind: a slot that now holds another glyph is rasterised again even at the same size) and
/// the divider, a thin quad at [`DIVIDER_OPACITY`] of the ink.
fn paint_stats_glyphs(
    glass: &mut GlassWindow,
    placed: Option<&StatsPlaced>,
    glyphs: &mut GlyphPx,
    colours: Colours,
) {
    let (colour, shadow) = glyph_colours(colours);
    for n in 0..MAX_STAT_GLYPHS {
        let item = placed.and_then(|p| p.glyphs.get(n));
        if glyphs.stats_glyph[n] != item.map(|s| s.glyph) {
            glyphs.stats[n] = 0;
            glyphs.stats_glyph[n] = item.map(|s| s.glyph);
        }
        glyph_quads_at(
            glass,
            item.map_or(Glyph::StatCpu, |s| s.glyph),
            item.map(|s| GlyphBox {
                opacity: s.opacity,
                ..GlyphBox::of(s.rect)
            }),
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
    match placed.and_then(|p| p.divider) {
        Some(rect) => glass.set_quad(
            QUAD_STATS_DIVIDER,
            QuadSpec {
                z: Z_CONTENT,
                rect: rect_f(rect),
                radius: 0.0,
                fill: Fill::Solid(colours.0),
                image: None,
                opacity: DIVIDER_OPACITY,
            },
        ),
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
