//! The media item's part of a bar's window: the hover plates of its parts, the cover (or the app's icon or a note on a plate)
//! and the three buttons, each in the ink of its own element.

use std::sync::Arc;

use dbb_glass::{Alpha, Fill, RectF};
use dbb_win::glyph::Glyph;

use super::media_state::MediaDraw;
use super::paint::{glyph_colours, glyph_quads_at, rect_f, Colours, GlyphBox};
use super::plates::plate_quad;
use super::{
    GlyphPx, IMAGE_MEDIA_COVER, IMAGE_MEDIA_ICON, IMAGE_MEDIA_NEXT, IMAGE_MEDIA_NOTE,
    IMAGE_MEDIA_PLAY, IMAGE_MEDIA_PREV, QUAD_MEDIA_COVER, QUAD_MEDIA_DIVIDER, QUAD_MEDIA_ICON,
    QUAD_MEDIA_NEXT, QUAD_MEDIA_NEXT_SHADOW, QUAD_MEDIA_NOTE, QUAD_MEDIA_NOTE_SHADOW,
    QUAD_MEDIA_PLATE, QUAD_MEDIA_PLAY, QUAD_MEDIA_PLAY_SHADOW, QUAD_MEDIA_PREV,
    QUAD_MEDIA_PREV_SHADOW, QUAD_MEDIA_VOLUME_FILL, QUAD_MEDIA_VOLUME_KNOB,
    QUAD_MEDIA_VOLUME_PLATE, QUAD_MEDIA_VOLUME_TRACK, Z_CONTENT,
};
use crate::apps::icons::IconImage;
use crate::bar::Rect;
use crate::glass_window::{GlassWindow, Look, QuadSpec};
use crate::top_bar::compose::{Frame, Item, MediaBoxes};
use crate::top_bar::input;
use crate::top_bar::media_volume::knob_x;
use crate::top_bar::style::{self, Ink};

/// A disabled button is drawn at this opacity (docs/media-player.md 5.2).
const DISABLED_OPACITY: f32 = 0.35;
/// The plate behind the app's icon or the note, as a share of the ink's opacity.
const COVER_PLATE_ALPHA: f32 = 0.16;
/// The icon or the note inside the cover's box, as a share of its side.
const COVER_PICTURE: f32 = 0.8;
/// The slider's track and the divider, as a share of the ink's opacity (the dock's divider: 0.28); the filled part of the
/// track, and while the app is muted.
const TRACK_ALPHA: f32 = 0.28;
const DIVIDER_ALPHA: f32 = 0.28;
const FILL_ALPHA: f32 = 0.9;
const MUTED_FILL_ALPHA: f32 = 0.4;

/// The four parts that have a hover plate, in the order of their quad slots.
const PARTS: [Item; 4] = [
    Item::MediaInfo,
    Item::MediaPrev,
    Item::MediaPlay,
    Item::MediaNext,
];

/// Puts the media item into the window's model, or takes it out when `frame` has none. Its texts are drawn with the other
/// labels (`paint::paint_labels`).
pub(super) fn paint_media(
    glass: &mut GlassWindow,
    frame: &Frame,
    glyphs: &mut GlyphPx,
    pointer: input::State,
    look: &Look,
    ink_of: &dyn Fn(Item) -> Ink,
    draw: Option<&MediaDraw>,
) {
    let colours = |item: Item| {
        let ink = ink_of(item);
        let rgb = style::text_rgb(ink);
        ([rgb[0], rgb[1], rgb[2], 1.0], style::shadow_rgba(look, ink))
    };
    let (Some(boxes), Some(draw)) = (frame.media.as_ref(), draw) else {
        clear_media(glass, glyphs);
        return;
    };
    paint_plates(glass, frame, pointer, ink_of);
    paint_cover(glass, boxes, glyphs, draw, &colours);
    paint_buttons(glass, boxes, glyphs, &colours);
    paint_slider(glass, boxes, draw, pointer, ink_of, &colours);
    paint_divider(glass, boxes, &colours);
}

/// Nothing of the item is on the bar: its quads and pictures go.
fn clear_media(glass: &mut GlassWindow, glyphs: &mut GlyphPx) {
    for n in 0..PARTS.len() {
        glass.clear_quad(QUAD_MEDIA_PLATE + n);
    }
    clear_slider(glass);
    glass.clear_quad(QUAD_MEDIA_DIVIDER);
    for quad in [QUAD_MEDIA_COVER, QUAD_MEDIA_ICON] {
        glass.clear_quad(quad);
    }
    for image in [IMAGE_MEDIA_COVER, IMAGE_MEDIA_ICON] {
        glass.clear_image(image);
    }
    let note = (IMAGE_MEDIA_NOTE, QUAD_MEDIA_NOTE, QUAD_MEDIA_NOTE_SHADOW);
    let buttons = [
        (IMAGE_MEDIA_PREV, QUAD_MEDIA_PREV, QUAD_MEDIA_PREV_SHADOW),
        (IMAGE_MEDIA_PLAY, QUAD_MEDIA_PLAY, QUAD_MEDIA_PLAY_SHADOW),
        (IMAGE_MEDIA_NEXT, QUAD_MEDIA_NEXT, QUAD_MEDIA_NEXT_SHADOW),
    ];
    for (image, quad, shadow) in buttons.into_iter().chain([note]) {
        glass.clear_quad(quad);
        glass.clear_quad(shadow);
        glass.clear_image(image);
    }
    *glyphs = GlyphPx {
        media_prev: 0,
        media_play: 0,
        media_play_glyph: None,
        media_next: 0,
        media_note: 0,
        media_cover: (0, 0),
        media_icon: 0,
        ..*glyphs
    };
}

/// The hover plates of the four parts: the one the pointer is on, stronger while pressed. A disabled button is under no
/// pointer (`Frame::item_at`), so it never gets one.
fn paint_plates(
    glass: &mut GlassWindow,
    frame: &Frame,
    pointer: input::State,
    ink_of: &dyn Fn(Item) -> Ink,
) {
    let pressed = pointer.pressed_item();
    for (n, item) in PARTS.into_iter().enumerate() {
        let lit = pointer.hover == Some(item) || pressed == Some(item);
        match frame.area(item) {
            Some(rect) if lit => glass.set_quad(
                QUAD_MEDIA_PLATE + n,
                plate_quad(rect, pressed == Some(item), ink_of(item)),
            ),
            _ => glass.clear_quad(QUAD_MEDIA_PLATE + n),
        }
    }
}

/// A square of `share` of `r`'s side, centred in it.
fn inset(r: Rect, share: f32) -> RectF {
    let side = r.width() as f32 * share;
    let (cx, cy) = (
        (r.left + r.right) as f32 / 2.0,
        (r.top + r.bottom) as f32 / 2.0,
    );
    RectF {
        x: cx - side / 2.0,
        y: cy - side / 2.0,
        w: side,
        h: side,
    }
}

const NOTE_IDS: (usize, usize, usize) = (IMAGE_MEDIA_NOTE, QUAD_MEDIA_NOTE, QUAD_MEDIA_NOTE_SHADOW);

/// The note is off the bar.
fn clear_note(glass: &mut GlassWindow, glyphs: &mut GlyphPx) {
    glyph_quads_at(
        glass,
        Glyph::MusicNote,
        None,
        NOTE_IDS,
        &mut glyphs.media_note,
        [0.0; 4],
        [0.0; 4],
    );
}

/// The app's icon is off the bar.
fn clear_icon(glass: &mut GlassWindow, glyphs: &mut GlyphPx) {
    glass.clear_quad(QUAD_MEDIA_ICON);
    glass.clear_image(IMAGE_MEDIA_ICON);
    glyphs.media_icon = 0;
}

/// The cover's quad: the picture (white fill: its own colours) or a plate, with the corner radius of the box.
fn cover_quad(boxes: &MediaBoxes, rect: Rect, image: Option<usize>, fill: [f32; 4]) -> QuadSpec {
    QuadSpec {
        z: Z_CONTENT,
        rect: rect_f(rect),
        radius: boxes.cover_radius as f32,
        fill: Fill::Solid(fill),
        image,
        opacity: 1.0,
    }
}

/// The cover: its picture when the session has one; else a plate with the app's icon, else a note. A picture is uploaded
/// again only when it changed.
fn paint_cover(
    glass: &mut GlassWindow,
    boxes: &MediaBoxes,
    glyphs: &mut GlyphPx,
    draw: &MediaDraw,
    colours: &Colours<'_>,
) {
    let Some(rect) = boxes.cover else {
        // `top_bar.media_cover` is off.
        glass.clear_quad(QUAD_MEDIA_COVER);
        glass.clear_image(IMAGE_MEDIA_COVER);
        glyphs.media_cover = (0, 0);
        clear_icon(glass, glyphs);
        clear_note(glass, glyphs);
        return;
    };
    if let Some(pic) = &draw.cover {
        if glyphs.media_cover != (pic.hash, pic.size) {
            let (rgba, size) = (&pic.rgba, pic.size);
            match glass.set_image(IMAGE_MEDIA_COVER, rgba, size, size, Alpha::Premultiplied) {
                Ok(()) => glyphs.media_cover = (pic.hash, pic.size),
                Err(e) => log::warn!("top bar media cover: {e}"),
            }
        }
        let quad = cover_quad(boxes, rect, Some(IMAGE_MEDIA_COVER), [1.0; 4]);
        glass.set_quad(QUAD_MEDIA_COVER, quad);
        clear_icon(glass, glyphs);
        clear_note(glass, glyphs);
        return;
    }
    // No cover: a plate in the element's ink, and on it the app's icon or a note.
    glass.clear_image(IMAGE_MEDIA_COVER);
    glyphs.media_cover = (0, 0);
    let (c, _) = colours(Item::MediaInfo);
    let plate = cover_quad(boxes, rect, None, [c[0], c[1], c[2], COVER_PLATE_ALPHA]);
    glass.set_quad(QUAD_MEDIA_COVER, plate);
    let picture = inset(rect, COVER_PICTURE);
    match &draw.icon {
        Some(icon) => {
            paint_icon(glass, glyphs, icon, picture);
            clear_note(glass, glyphs);
        }
        None => {
            clear_icon(glass, glyphs);
            paint_note(glass, glyphs, picture, colours);
        }
    }
}

/// The app's icon on the cover's plate, in its own colours.
fn paint_icon(glass: &mut GlassWindow, glyphs: &mut GlyphPx, icon: &Arc<IconImage>, at: RectF) {
    let key = Arc::as_ptr(icon) as usize;
    if glyphs.media_icon != key {
        match glass.set_image(
            IMAGE_MEDIA_ICON,
            &icon.rgba,
            icon.w,
            icon.h,
            Alpha::Premultiplied,
        ) {
            Ok(()) => glyphs.media_icon = key,
            Err(e) => log::warn!("top bar media icon: {e}"),
        }
    }
    let spec = QuadSpec {
        z: Z_CONTENT,
        rect: at,
        radius: 0.0,
        fill: Fill::Solid([1.0; 4]),
        image: Some(IMAGE_MEDIA_ICON),
        opacity: 1.0,
    };
    glass.set_quad(QUAD_MEDIA_ICON, spec);
}

/// A music note in the element's ink on the cover's plate, for a session whose app has no icon.
fn paint_note(glass: &mut GlassWindow, glyphs: &mut GlyphPx, at: RectF, colours: &Colours<'_>) {
    let (colour, shadow) = glyph_colours(colours, Item::MediaInfo);
    let (left, top) = (at.x.round() as i32, at.y.round() as i32);
    let side = at.w.round() as i32;
    let rect = Rect {
        left,
        top,
        right: left + side,
        bottom: top + side,
    };
    glyph_quads_at(
        glass,
        Glyph::MusicNote,
        Some(GlyphBox::of(rect)),
        NOTE_IDS,
        &mut glyphs.media_note,
        colour,
        shadow,
    );
}

/// The slider is off the bar.
fn clear_slider(glass: &mut GlassWindow) {
    for quad in [
        QUAD_MEDIA_VOLUME_PLATE,
        QUAD_MEDIA_VOLUME_TRACK,
        QUAD_MEDIA_VOLUME_FILL,
        QUAD_MEDIA_VOLUME_KNOB,
    ] {
        glass.clear_quad(quad);
    }
}

/// A flat quad in `rgb` at `alpha`, `radius` rounded.
fn flat(rect: RectF, radius: f32, rgb: [f32; 4], alpha: f32, z: i32) -> QuadSpec {
    QuadSpec {
        z,
        rect,
        radius,
        fill: Fill::Solid([rgb[0], rgb[1], rgb[2], alpha]),
        image: None,
        opacity: 1.0,
    }
}

/// The volume slider: the hover plate while the pointer is on it or drags it, the track, the filled part up to the knob
/// (dim while the app is muted) and the knob. Nothing without a slider in the frame or a level to show.
fn paint_slider(
    glass: &mut GlassWindow,
    boxes: &MediaBoxes,
    draw: &MediaDraw,
    pointer: input::State,
    ink_of: &dyn Fn(Item) -> Ink,
    colours: &Colours<'_>,
) {
    let (Some(slider), Some(level)) = (boxes.slider, draw.volume) else {
        clear_slider(glass);
        return;
    };
    let item = Item::MediaVolume;
    let dragging = pointer.dragging();
    if pointer.hover == Some(item) || dragging {
        let plate = plate_quad(slider.plate, dragging, ink_of(item));
        glass.set_quad(QUAD_MEDIA_VOLUME_PLATE, plate);
    } else {
        glass.clear_quad(QUAD_MEDIA_VOLUME_PLATE);
    }
    let (ink, _) = colours(item);
    let t = slider.track;
    let radius = t.height() as f32 / 2.0;
    glass.set_quad(
        QUAD_MEDIA_VOLUME_TRACK,
        flat(rect_f(t), radius, ink, TRACK_ALPHA, Z_CONTENT),
    );
    let cx = knob_x(t, level.percent);
    let filled = RectF {
        w: (cx - t.left as f32).max(0.0),
        ..rect_f(t)
    };
    if filled.w > 0.0 {
        let alpha = if level.muted {
            MUTED_FILL_ALPHA
        } else {
            FILL_ALPHA
        };
        glass.set_quad(
            QUAD_MEDIA_VOLUME_FILL,
            flat(filled, radius, ink, alpha, Z_CONTENT + 1),
        );
    } else {
        glass.clear_quad(QUAD_MEDIA_VOLUME_FILL);
    }
    let d = slider.knob as f32;
    let cy = (t.top + t.bottom) as f32 / 2.0;
    let knob = RectF {
        x: cx - d / 2.0,
        y: cy - d / 2.0,
        w: d,
        h: d,
    };
    glass.set_quad(
        QUAD_MEDIA_VOLUME_KNOB,
        flat(knob, d / 2.0, ink, 1.0, Z_CONTENT + 2),
    );
}

/// The thin line between the item and the tray row, in the ink behind the gap (the tray icons' ink: no plate of an item
/// decides it), at the strength of the dock's divider.
fn paint_divider(glass: &mut GlassWindow, boxes: &MediaBoxes, colours: &Colours<'_>) {
    match boxes.divider {
        Some(r) => {
            let (ink, _) = colours(Item::TrayIcon(0));
            glass.set_quad(
                QUAD_MEDIA_DIVIDER,
                flat(rect_f(r), 0.0, ink, DIVIDER_ALPHA, Z_CONTENT),
            );
        }
        None => glass.clear_quad(QUAD_MEDIA_DIVIDER),
    }
}

/// The three buttons' glyphs; a disabled one is dim. A button that did not fit the bar is not drawn.
fn paint_buttons(
    glass: &mut GlassWindow,
    boxes: &MediaBoxes,
    glyphs: &mut GlyphPx,
    colours: &Colours<'_>,
) {
    // The middle button has a drawing per state: another one is rasterised again at the same size.
    if glyphs.media_play_glyph != Some(boxes.play_glyph) {
        glyphs.media_play = 0;
        glyphs.media_play_glyph = Some(boxes.play_glyph);
    }
    let buttons = [
        (
            Item::MediaPrev,
            Glyph::MediaPrevious,
            boxes.prev,
            (IMAGE_MEDIA_PREV, QUAD_MEDIA_PREV, QUAD_MEDIA_PREV_SHADOW),
            boxes.on[0],
        ),
        (
            Item::MediaPlay,
            boxes.play_glyph,
            Some(boxes.play),
            (IMAGE_MEDIA_PLAY, QUAD_MEDIA_PLAY, QUAD_MEDIA_PLAY_SHADOW),
            boxes.on[1],
        ),
        (
            Item::MediaNext,
            Glyph::MediaNext,
            boxes.next,
            (IMAGE_MEDIA_NEXT, QUAD_MEDIA_NEXT, QUAD_MEDIA_NEXT_SHADOW),
            boxes.on[2],
        ),
    ];
    let px = [
        &mut glyphs.media_prev,
        &mut glyphs.media_play,
        &mut glyphs.media_next,
    ];
    for ((item, glyph, rect, ids, on), px_in_use) in buttons.into_iter().zip(px) {
        let (colour, shadow) = glyph_colours(colours, item);
        let place = rect.map(|r| GlyphBox {
            opacity: if on { 1.0 } else { DISABLED_OPACITY },
            ..GlyphBox::of(r)
        });
        glyph_quads_at(glass, glyph, place, ids, px_in_use, colour, shadow);
    }
}
