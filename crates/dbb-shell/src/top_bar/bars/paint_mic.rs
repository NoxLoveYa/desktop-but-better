//! The microphone item's glyph and its in-use dot (`docs/audio-items.md` 5.1).

use dbb_glass::Fill;
use dbb_win::glyph::Glyph;

use super::paint::{glyph_colours, glyph_quads, rect_f, Colours};
use super::slots::{IMAGE_MIC, QUAD_MIC, QUAD_MIC_DOT, QUAD_MIC_SHADOW, Z_CONTENT};
use super::GlyphPx;
use crate::glass_window::{GlassWindow, QuadSpec};
use crate::top_bar::compose::{Frame, Item};

/// The in-use dot's colour, `#FF9F0A`, in both colour schemes: the one colour on an otherwise monochrome bar (the owner's
/// decision D4).
pub(super) const DOT_ORANGE: [f32; 4] = [1.0, 159.0 / 255.0, 10.0 / 255.0, 1.0];

/// The dot's colour: orange, or in high contrast (`hc_text`: the theme's text colour) that colour, so the dot is one the
/// theme chose.
pub(super) fn dot_colour(hc_text: Option<[f32; 4]>) -> [f32; 4] {
    hc_text.unwrap_or(DOT_ORANGE)
}

/// The microphone and, while an app captures, the dot over the glyph's top-right corner. The plain and the muted drawing
/// share one image slot: the other one is rasterised again even at the same size.
pub(super) fn paint_mic(
    glass: &mut GlassWindow,
    frame: &Frame,
    glyphs: &mut GlyphPx,
    colours: &Colours<'_>,
    dot_ink: [f32; 4],
) {
    let (colour, shadow) = glyph_colours(colours, Item::Microphone);
    let kind = frame.microphone.map(|m| m.kind);
    if glyphs.microphone_glyph != kind {
        glyphs.microphone = 0;
        glyphs.microphone_glyph = kind;
    }
    glyph_quads(
        glass,
        kind.unwrap_or(Glyph::Mic),
        frame.microphone.map(|m| m.glyph),
        (IMAGE_MIC, QUAD_MIC, QUAD_MIC_SHADOW),
        &mut glyphs.microphone,
        colour,
        shadow,
    );
    match frame.microphone.and_then(|m| m.dot) {
        Some(d) => glass.set_quad(
            QUAD_MIC_DOT,
            QuadSpec {
                z: Z_CONTENT + 1,
                rect: rect_f(d),
                radius: d.width() as f32 / 2.0,
                fill: Fill::Solid(dot_ink),
                image: None,
                opacity: 1.0,
            },
        ),
        None => glass.clear_quad(QUAD_MIC_DOT),
    }
}
