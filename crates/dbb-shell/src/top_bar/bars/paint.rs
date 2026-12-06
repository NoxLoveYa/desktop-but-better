//! The content of a bar's window: text, glyphs, tray icons and the quads that go with them.

use dbb_glass::{Alpha, Fill, RectF};
use dbb_win::glyph::{self, Glyph};

use super::plates::plate_quad;
use super::{
    GlyphPx, IMAGE_BATTERY, IMAGE_BELL, IMAGE_LOGO, IMAGE_MORE, IMAGE_NETWORK, IMAGE_TRAY,
    IMAGE_TRAY_ICON, IMAGE_VOLUME, ITEMS, QUAD_BATTERY, QUAD_BATTERY_SHADOW, QUAD_BELL,
    QUAD_BELL_SHADOW, QUAD_LOGO, QUAD_LOGO_SHADOW, QUAD_MORE, QUAD_MORE_PLATE, QUAD_MORE_SHADOW,
    QUAD_NETWORK, QUAD_NETWORK_SHADOW, QUAD_TRAY, QUAD_TRAY_ICON, QUAD_TRAY_PLATE,
    QUAD_TRAY_SHADOW, QUAD_VOLUME, QUAD_VOLUME_SHADOW, TEXT_BATTERY, TEXT_CLOCK, TEXT_NAME,
    TEXT_SHADOW, TEXT_TITLE, Z_CONTENT,
};
use crate::bar::Rect;
use crate::glass_window::{GlassWindow, Look, QuadSpec, TextSpec};
use crate::top_bar::compose::{Area, Frame, Item};
use crate::top_bar::input;
use crate::top_bar::style::{self, Ink};
use crate::top_bar::tray_row::MAX_INLINE;
use crate::tray::IconView;

pub(super) fn rect_f(r: Rect) -> RectF {
    RectF {
        x: r.left as f32,
        y: r.top as f32,
        w: r.width() as f32,
        h: r.height() as f32,
    }
}

/// A glyph of the bar: its image in `image` (rasterised again only when `px` changed) and a quad that tints it, with
/// the one-pixel shadow quad under it. `None` for `rect`: the glyph is gone.
#[allow(clippy::too_many_arguments)]
fn glyph_quads(
    glass: &mut GlassWindow,
    which: Glyph,
    rect: Option<Rect>,
    (image, quad, shadow_quad): (usize, usize, usize),
    px_in_use: &mut u32,
    colour: [f32; 4],
    shadow: [f32; 4],
) {
    let Some(r) = rect else {
        glass.clear_quad(quad);
        glass.clear_quad(shadow_quad);
        glass.clear_image(image);
        *px_in_use = 0;
        return;
    };
    let px = r.width().max(1) as u32;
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
        opacity: 1.0,
    };
    let at = rect_f(r);
    glass.set_quad(
        shadow_quad,
        quad_at(
            Z_CONTENT - 1,
            RectF {
                y: at.y + 1.0,
                ..at
            },
            shadow,
        ),
    );
    glass.set_quad(quad, quad_at(Z_CONTENT, at, colour));
}

/// What `paint` needs of the tray icons: the list the frame's icon boxes are of, and the hash of the picture each of the
/// window's image slots holds.
pub(super) struct TrayPaint<'a> {
    pub(super) icons: &'a [IconView],
    pub(super) uploaded: &'a mut Vec<u64>,
}

/// Puts the tray icons' pictures in their quads (an icon without a picture is a dim disc) and takes the quads and images of
/// the icons that are not drawn any more away. A picture is uploaded again only when its hash changed.
fn tray_icon_quads(glass: &mut GlassWindow, frame: &Frame, tray: TrayPaint<'_>, colour: [f32; 4]) {
    let TrayPaint { icons, uploaded } = tray;
    uploaded.resize(MAX_INLINE, 0);
    for (n, held) in uploaded.iter_mut().enumerate() {
        let (image, quad) = (IMAGE_TRAY_ICON + n, QUAD_TRAY_ICON + n);
        let Some(rect) = frame.tray_icons.get(n).copied() else {
            glass.clear_quad(quad);
            if *held != 0 {
                glass.clear_image(image);
                *held = 0;
            }
            continue;
        };
        match icons.get(n).and_then(|v| v.image.as_ref()) {
            Some(img) => {
                if *held != img.hash {
                    match glass.set_image(image, &img.rgba, img.w, img.h, Alpha::Straight) {
                        Ok(()) => *held = img.hash,
                        Err(e) => log::warn!("top bar tray icon {n}: {e}"),
                    }
                }
                // White fill: the picture's own colours (the quad's fill tints the texel).
                let spec = QuadSpec {
                    z: Z_CONTENT,
                    rect: rect_f(rect),
                    radius: 0.0,
                    fill: Fill::Solid([1.0; 4]),
                    image: Some(image),
                    opacity: 1.0,
                };
                glass.set_quad(quad, spec);
            }
            None => {
                let fill = [colour[0], colour[1], colour[2], 0.35];
                let spec = QuadSpec {
                    z: Z_CONTENT,
                    rect: rect_f(rect),
                    radius: rect.width() as f32 / 2.0,
                    fill: Fill::Solid(fill),
                    image: None,
                    opacity: 1.0,
                };
                glass.set_quad(quad, spec);
            }
        }
    }
}

/// The text colour and its soft shadow (straight RGBA) of one element.
type Colours<'a> = dyn Fn(Item) -> ([f32; 4], [f32; 4]) + 'a;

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
    paint_labels(glass, frame, &colours);
    paint_plates(glass, frame, pointer, ink_of);
    paint_glyphs(glass, frame, glyphs, &colours);
    tray_icon_quads(glass, frame, tray, colours(Item::TrayIcon(0)).0);
}

/// The texts: name, title, clock and battery percentage.
fn paint_labels(glass: &mut GlassWindow, frame: &Frame, colours: &Colours<'_>) {
    let labels = [
        (TEXT_NAME, &frame.name, Item::AppName),
        (TEXT_TITLE, &frame.title, Item::AppName),
        (TEXT_CLOCK, &frame.clock, Item::Clock),
        (TEXT_BATTERY, &frame.battery_text, Item::Battery),
    ];
    for (slot, label, item) in labels {
        let Some(l) = label else {
            glass.clear_text(slot);
            continue;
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
    // The plates of the tray icons and of the "more" item: they come and go with the row.
    let plate_of = |item: Item| frame.areas.iter().find(|a: &&Area| a.item == item);
    let more = Item::TrayMore;
    match plate_of(more) {
        Some(a) if pointer.hover == Some(more) || pressed == Some(more) => glass.set_quad(
            QUAD_MORE_PLATE,
            plate_quad(a.rect, pressed == Some(more), ink_of(more)),
        ),
        _ => glass.clear_quad(QUAD_MORE_PLATE),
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
fn glyph_colours(colours: &Colours<'_>, item: Item) -> ([f32; 4], [f32; 4]) {
    let (colour, shadow) = colours(item);
    (colour, [shadow[0], shadow[1], shadow[2], shadow[3] * 0.6])
}

/// The glyphs, in the order of their slots: Windows, bell, speaker, network, battery, the chevron and the "more" item.
fn paint_glyphs(
    glass: &mut GlassWindow,
    frame: &Frame,
    glyphs: &mut GlyphPx,
    colours: &Colours<'_>,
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
    paint_tray_glyphs(glass, frame, glyphs, colours);
}

/// The speaker, the network glyph and the battery: each has a drawing per state, so another one is rasterised again even
/// at the same size.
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

/// The tray chevron and the "more" item.
fn paint_tray_glyphs(
    glass: &mut GlassWindow,
    frame: &Frame,
    glyphs: &mut GlyphPx,
    colours: &Colours<'_>,
) {
    // The tray chevron points left while the icons are hidden ("show") and right while they are shown ("hide"): another
    // direction is rasterised again at the same size. The "more" item is a chevron pointing down (the popover opens under it).
    let (colour, glyph_shadow) = glyph_colours(colours, Item::Tray);
    let chevron = if frame.tray_open {
        Glyph::ChevronRight
    } else {
        Glyph::ChevronLeft
    };
    if glyphs.tray_glyph != Some(chevron) {
        glyphs.tray = 0;
        glyphs.tray_glyph = Some(chevron);
    }
    glyph_quads(
        glass,
        chevron,
        frame.tray,
        (IMAGE_TRAY, QUAD_TRAY, QUAD_TRAY_SHADOW),
        &mut glyphs.tray,
        colour,
        glyph_shadow,
    );
    // The "more" item and the icons have no glass plate: they take the ink the bar's own backdrop asks for.
    let (more_colour, more_shadow) = glyph_colours(colours, Item::TrayMore);
    glyph_quads(
        glass,
        Glyph::ChevronDown,
        frame.tray_more,
        (IMAGE_MORE, QUAD_MORE, QUAD_MORE_SHADOW),
        &mut glyphs.more,
        more_colour,
        more_shadow,
    );
}
