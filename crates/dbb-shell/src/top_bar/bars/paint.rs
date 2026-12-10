//! The content of a bar's window: text, glyphs, tray icons and the quads that go with them.

use dbb_glass::{Alpha, Fill, RectF};
use dbb_win::glyph::{self, Glyph};

use super::paint_mic::{dot_colour, paint_mic};
use super::paint_status::{paint_bluetooth, paint_stats};
use super::paint_tray::{paint_tray_glyphs, tray_icon_quads, TrayPaint};
use super::plates::plate_quad;
use super::{
    GlyphPx, IMAGE_BATTERY, IMAGE_BELL, IMAGE_DISPLAY, IMAGE_LOGO, IMAGE_NETWORK, IMAGE_VOLUME,
    ITEMS, QUAD_BATTERY, QUAD_BATTERY_SHADOW, QUAD_BELL, QUAD_BELL_SHADOW, QUAD_BLUETOOTH_PLATE,
    QUAD_DISPLAY, QUAD_DISPLAY_PLATE, QUAD_DISPLAY_SHADOW, QUAD_KEYBOARD_PLATE, QUAD_LOGO,
    QUAD_LOGO_SHADOW, QUAD_MIC_PLATE, QUAD_MORE_PLATE, QUAD_NETWORK, QUAD_NETWORK_SHADOW,
    QUAD_STATS_PLATE, QUAD_TRAY_PLATE, QUAD_VOLUME, QUAD_VOLUME_SHADOW, TEXT_BATTERY, TEXT_CLOCK,
    TEXT_KEYBOARD, TEXT_MEDIA_ARTIST, TEXT_MEDIA_TITLE, TEXT_NAME, TEXT_SHADOW, TEXT_TITLE,
    Z_CONTENT,
};
use crate::bar::Rect;
use crate::glass_window::{GlassWindow, Look, Paint, QuadSpec, TextSpec};
use crate::top_bar::compose::{Area, Frame, Item, Label};
use crate::top_bar::input;
use crate::top_bar::style::{self, Ink};
use crate::top_bar::tray_motion::Drawn;
use crate::top_bar::tray_row::MAX_INLINE;

pub(super) fn rect_f(r: Rect) -> RectF {
    RectF {
        x: r.left as f32,
        y: r.top as f32,
        w: r.width() as f32,
        h: r.height() as f32,
    }
}

/// Where a glyph is drawn: its quad (it may be smaller than the drawing is rasterised at while the glyph moves), the size
/// the drawing is rasterised at, and its opacity.
#[derive(Clone, Copy)]
pub(super) struct GlyphBox {
    pub(super) rect: RectF,
    pub(super) px: u32,
    pub(super) opacity: f32,
}

impl GlyphBox {
    /// A glyph at rest in its box.
    pub(super) fn of(r: Rect) -> Self {
        Self {
            rect: rect_f(r),
            px: r.width().max(1) as u32,
            opacity: 1.0,
        }
    }
}

/// A glyph of the bar at rest: [`glyph_quads_at`] in its box. `None` for `rect`: the glyph is gone.
#[allow(clippy::too_many_arguments)]
pub(super) fn glyph_quads(
    glass: &mut GlassWindow,
    which: Glyph,
    rect: Option<Rect>,
    ids: (usize, usize, usize),
    px_in_use: &mut u32,
    colour: [f32; 4],
    shadow: [f32; 4],
) {
    glyph_quads_at(
        glass,
        which,
        rect.map(GlyphBox::of),
        ids,
        px_in_use,
        colour,
        shadow,
    );
}

/// A glyph of the bar: its image in `image` (rasterised again only when its `px` changed) and a quad that tints it, with
/// the one-pixel shadow quad under it. `None` for `place`: the glyph is gone.
#[allow(clippy::too_many_arguments)]
pub(super) fn glyph_quads_at(
    glass: &mut GlassWindow,
    which: Glyph,
    place: Option<GlyphBox>,
    (image, quad, shadow_quad): (usize, usize, usize),
    px_in_use: &mut u32,
    colour: [f32; 4],
    shadow: [f32; 4],
) {
    let Some(GlyphBox { rect, px, opacity }) = place else {
        glass.clear_quad(quad);
        glass.clear_quad(shadow_quad);
        glass.clear_image(image);
        *px_in_use = 0;
        return;
    };
    if *px_in_use != px {
        match glyph::rasterize(which, px) {
            Some(img) => {
                match glass.set_image(image, &img.rgba, img.size[0], img.size[1], Alpha::Straight) {
                    Ok(()) => *px_in_use = px,
                    Err(e) => log::warn!("top bar glyph {which:?}: {e}"),
                }
            }
            None => log::warn!("top bar glyph {which:?}: none at {px} px"),
        }
    }
    let quad_at = |z: i32, rect: RectF, fill: [f32; 4]| QuadSpec {
        z,
        rect,
        radius: 0.0,
        fill: Fill::Solid(fill),
        image: Some(image),
        opacity,
    };
    glass.set_quad(
        shadow_quad,
        quad_at(
            Z_CONTENT - 1,
            RectF {
                y: rect.y + 1.0,
                ..rect
            },
            shadow,
        ),
    );
    glass.set_quad(quad, quad_at(Z_CONTENT, rect, colour));
}

/// The text colour and its soft shadow (straight RGBA) of one element.
pub(super) type Colours<'a> = dyn Fn(Item) -> ([f32; 4], [f32; 4]) + 'a;

/// Puts the content of `frame` into the window's model: text, hover plates, the glyphs, each in the colours of its
/// element's ink (`ink_of`: the glass behind an element can decide its colour while the wallpaper decides the others').
/// Labels are rasterised again only when their text or style changed.
pub(super) fn paint(
    glass: &mut GlassWindow,
    frame: &Frame,
    glyphs: &mut GlyphPx,
    pointer: input::State,
    look: &Look,
    ink_of: &dyn Fn(Item) -> Ink,
    tray: TrayPaint<'_>,
) {
    // Text colour and its soft shadow (straight RGBA) of one element.
    let colours = |item: Item| {
        let ink = ink_of(item);
        let rgb = style::text_rgb(ink);
        ([rgb[0], rgb[1], rgb[2], 1.0], style::shadow_rgba(look, ink))
    };
    let moving = tray.motion.as_ref().map(|m| m.drawn);
    // The in-use dot is orange; in high contrast it takes the theme's text colour (read only then).
    let hc_text = matches!(look.paint, Paint::HighContrast(_)).then(|| {
        let [r, g, b, _] = crate::menu::style::system_hc().text;
        [r, g, b, 1.0]
    });
    let dot = dot_colour(hc_text);
    paint_labels(glass, frame, &colours);
    paint_stats(glass, frame, &colours);
    paint_plates(glass, frame, pointer, ink_of);
    paint_glyphs(glass, frame, glyphs, &colours, (moving, dot));
    tray_icon_quads(glass, frame, tray, colours(Item::TrayIcon(0)).0);
}

/// The texts: name, title, clock, keyboard layout, battery percentage, and the media item's title and artist.
fn paint_labels(glass: &mut GlassWindow, frame: &Frame, colours: &Colours<'_>) {
    let labels = [
        (TEXT_NAME, &frame.name, Item::AppName),
        (TEXT_TITLE, &frame.title, Item::AppName),
        (TEXT_CLOCK, &frame.clock, Item::Clock),
        (TEXT_KEYBOARD, &frame.keyboard_text, Item::Keyboard),
        (TEXT_BATTERY, &frame.battery_text, Item::Battery),
        (TEXT_MEDIA_TITLE, &frame.media_title, Item::MediaInfo),
        (TEXT_MEDIA_ARTIST, &frame.media_artist, Item::MediaInfo),
    ];
    for (slot, label, item) in labels {
        paint_label(glass, slot, label.as_ref(), item, colours);
    }
}

/// One text slot: `label` in the colours of `item`'s ink, or the slot cleared.
pub(super) fn paint_label(
    glass: &mut GlassWindow,
    slot: usize,
    label: Option<&Label>,
    item: Item,
    colours: &Colours<'_>,
) {
    let Some(l) = label else {
        glass.clear_text(slot);
        return;
    };
    let (colour, shadow) = colours(item);
    // No shadow in high contrast: the style without one is cheaper and sharper.
    let shadowed = shadow[3] > 0.0;
    let spec = TextSpec {
        text: &l.text,
        style: if shadowed {
            l.style.with_shadow(TEXT_SHADOW)
        } else {
            l.style
        },
        origin: l.origin,
        colour,
        z: Z_CONTENT,
        opacity: l.opacity,
        shadow_colour: shadow,
    };
    if let Err(e) = glass.set_text(slot, &spec) {
        log::debug!("top bar text {slot} ({:?}): {e}", l.text);
        glass.clear_text(slot);
    }
}

/// The hover plates of the items, of the "more" item and of the tray icons.
fn paint_plates(
    glass: &mut GlassWindow,
    frame: &Frame,
    pointer: input::State,
    ink_of: &dyn Fn(Item) -> Ink,
) {
    let pressed = pointer.pressed_item();
    for (slot, item) in ITEMS.into_iter().enumerate() {
        let lit = pointer.hover == Some(item) || pressed == Some(item);
        match frame.areas.iter().find(|a: &&Area| a.item == item) {
            Some(a) if lit => glass.set_quad(
                slot,
                plate_quad(a.rect, pressed == Some(item), ink_of(item)),
            ),
            _ => glass.clear_quad(slot),
        }
    }
    // The plates of the sun, the microphone, the keyboard, Bluetooth, stats and the "more" item (their slots are not among
    // the first eight), and of the tray icons: they come and go with the bar's items and the row.
    let plate_of = |item: Item| frame.areas.iter().find(|a: &&Area| a.item == item);
    for (item, slot) in [
        (Item::Display, QUAD_DISPLAY_PLATE),
        (Item::Microphone, QUAD_MIC_PLATE),
        (Item::Keyboard, QUAD_KEYBOARD_PLATE),
        (Item::Bluetooth, QUAD_BLUETOOTH_PLATE),
        (Item::Stats, QUAD_STATS_PLATE),
        (Item::TrayMore, QUAD_MORE_PLATE),
    ] {
        match plate_of(item) {
            Some(a) if pointer.hover == Some(item) || pressed == Some(item) => glass.set_quad(
                slot,
                plate_quad(a.rect, pressed == Some(item), ink_of(item)),
            ),
            _ => glass.clear_quad(slot),
        }
    }
    for n in 0..MAX_INLINE {
        let item = Item::TrayIcon(n as u16);
        match plate_of(item) {
            Some(a) if pointer.hover == Some(item) || pressed == Some(item) => glass.set_quad(
                QUAD_TRAY_PLATE + n,
                plate_quad(a.rect, pressed == Some(item), ink_of(item)),
            ),
            _ => glass.clear_quad(QUAD_TRAY_PLATE + n),
        }
    }
}

/// The glyph shadow is a copy one pixel down, at the strength of the text's.
pub(super) fn glyph_colours(colours: &Colours<'_>, item: Item) -> ([f32; 4], [f32; 4]) {
    let (colour, shadow) = colours(item);
    (colour, [shadow[0], shadow[1], shadow[2], shadow[3] * 0.6])
}

/// The glyphs, in the order of their slots: Windows, bell, speaker, microphone, network, battery, the chevron and the "more"
/// item (`moving`: what the tray row draws while it moves; `dot`: the microphone's in-use dot's colour).
fn paint_glyphs(
    glass: &mut GlassWindow,
    frame: &Frame,
    glyphs: &mut GlyphPx,
    colours: &Colours<'_>,
    (moving, dot): (Option<&Drawn>, [f32; 4]),
) {
    let (colour, glyph_shadow) = glyph_colours(colours, Item::Logo);
    glyph_quads(
        glass,
        Glyph::Windows,
        Some(frame.logo),
        (IMAGE_LOGO, QUAD_LOGO, QUAD_LOGO_SHADOW),
        &mut glyphs.logo,
        colour,
        glyph_shadow,
    );
    let (colour, glyph_shadow) = glyph_colours(colours, Item::Bell);
    glyph_quads(
        glass,
        Glyph::Bell,
        frame.bell,
        (IMAGE_BELL, QUAD_BELL, QUAD_BELL_SHADOW),
        &mut glyphs.bell,
        colour,
        glyph_shadow,
    );
    paint_status_glyphs(glass, frame, glyphs, colours);
    paint_mic(glass, frame, glyphs, colours, dot);
    paint_tray_glyphs(glass, frame, glyphs, colours, moving);
}

/// The speaker, the sun, the network glyph and the battery: all but the sun have a drawing per state, so another one is
/// rasterised again even at the same size.
fn paint_status_glyphs(
    glass: &mut GlassWindow,
    frame: &Frame,
    glyphs: &mut GlyphPx,
    colours: &Colours<'_>,
) {
    let (colour, glyph_shadow) = glyph_colours(colours, Item::Volume);
    // The speaker has a drawing per level: another one is rasterised again even at the same size.
    let speaker = frame.volume.map(|(_, g)| g);
    if glyphs.volume_glyph != speaker {
        glyphs.volume = 0;
        glyphs.volume_glyph = speaker;
    }
    let (which, rect) = frame
        .volume
        .map_or((Glyph::Speaker0, None), |(rect, g)| (g, Some(rect)));
    glyph_quads(
        glass,
        which,
        rect,
        (IMAGE_VOLUME, QUAD_VOLUME, QUAD_VOLUME_SHADOW),
        &mut glyphs.volume,
        colour,
        glyph_shadow,
    );
    // The sun never changes: rasterised again only when its size does.
    let (colour, glyph_shadow) = glyph_colours(colours, Item::Display);
    glyph_quads(
        glass,
        Glyph::Brightness,
        frame.display,
        (IMAGE_DISPLAY, QUAD_DISPLAY, QUAD_DISPLAY_SHADOW),
        &mut glyphs.display,
        colour,
        glyph_shadow,
    );
    // The network glyph changes with the connection and the signal, as the speaker does with the level.
    let (colour, glyph_shadow) = glyph_colours(colours, Item::Network);
    let connection = frame.network.map(|(_, g)| g);
    if glyphs.network_glyph != connection {
        glyphs.network = 0;
        glyphs.network_glyph = connection;
    }
    let (which, rect) = frame
        .network
        .map_or((Glyph::NetworkOff, None), |(rect, g)| (g, Some(rect)));
    glyph_quads(
        glass,
        which,
        rect,
        (IMAGE_NETWORK, QUAD_NETWORK, QUAD_NETWORK_SHADOW),
        &mut glyphs.network,
        colour,
        glyph_shadow,
    );
    paint_bluetooth(glass, frame, glyphs, colours);
    // The battery has a drawing per level, charging state and alert: another one is rasterised again at the same size.
    let (colour, glyph_shadow) = glyph_colours(colours, Item::Battery);
    let battery = frame.battery.map(|(_, g)| g);
    if glyphs.battery_glyph != battery {
        glyphs.battery = 0;
        glyphs.battery_glyph = battery;
    }
    let (which, rect) = frame
        .battery
        .map_or((Glyph::Battery5, None), |(rect, g)| (g, Some(rect)));
    glyph_quads(
        glass,
        which,
        rect,
        (IMAGE_BATTERY, QUAD_BATTERY, QUAD_BATTERY_SHADOW),
        &mut glyphs.battery,
        colour,
        glyph_shadow,
    );
}
