//! The tray row's part of a bar's window: the icons' pictures, the chevron and the "more" item, at rest from the frame's
//! boxes and while the row moves from what [`Motion`](crate::top_bar::tray_motion::Motion) says is drawn.

use std::collections::HashMap;
use std::sync::Arc;

use dbb_glass::{Alpha, Fill, RectF};
use dbb_win::glyph::Glyph;
use dbb_win::tray::table::IconKey;

use super::paint::{glyph_colours, glyph_quads_at, rect_f, Colours, GlyphBox};
use super::{
    GlyphPx, IMAGE_MORE, IMAGE_TRAY, IMAGE_TRAY_ICON, QUAD_MORE, QUAD_MORE_SHADOW, QUAD_TRAY,
    QUAD_TRAY_ICON, QUAD_TRAY_SHADOW, Z_CONTENT,
};
use crate::glass_window::{GlassWindow, QuadSpec};
use crate::top_bar::compose::{Frame, Item};
use crate::top_bar::tray_motion::{Drawn, Elem, Shown, MAX_SLOTS};
use crate::top_bar::tray_row::MAX_INLINE;
use crate::tray::model::Image;
use crate::tray::IconView;

/// The tray icons are drawn over the media item, which slides along the row's edge while the row moves: where a fading icon
/// and the item meet, the icon is on top.
const Z_ICON: i32 = Z_CONTENT + 1;

/// What `paint` needs of the tray row: the list the frame's icon boxes are of, the hash of the picture each of the window's
/// image slots holds, and, while the row moves, what is drawn.
pub(super) struct TrayPaint<'a> {
    pub(super) icons: &'a [IconView],
    pub(super) uploaded: &'a mut Vec<u64>,
    pub(super) motion: Option<MotionPaint<'a>>,
}

/// The row while it moves: its elements as drawn, and the pictures of the icons that left the list but are still on their way
/// out.
pub(super) struct MotionPaint<'a> {
    pub(super) drawn: &'a Drawn,
    pub(super) pictures: &'a HashMap<IconKey, Arc<Image>>,
}

/// What one picture slot of the window shows.
struct IconQuad<'a> {
    rect: RectF,
    opacity: f32,
    image: Option<&'a Arc<Image>>,
}

/// The box of a moving element: its slot's side times its scale, around its centre.
fn box_of(s: &Shown) -> RectF {
    let side = s.side * s.pose.scale;
    RectF {
        x: s.pose.cx - side / 2.0,
        y: s.cy - side / 2.0,
        w: side,
        h: side,
    }
}

/// The picture slots: slot `n` shows icon `n` of the list at rest, and whatever the run says while it moves.
fn icon_quads<'a>(
    frame: &Frame,
    icons: &'a [IconView],
    motion: Option<&'a MotionPaint<'a>>,
) -> Vec<Option<IconQuad<'a>>> {
    let mut quads: Vec<Option<IconQuad<'a>>> = (0..MAX_SLOTS).map(|_| None).collect();
    match motion {
        None => {
            for (n, r) in frame.tray_icons.iter().enumerate().take(MAX_INLINE) {
                quads[n] = Some(IconQuad {
                    rect: rect_f(*r),
                    opacity: 1.0,
                    image: icons.get(n).and_then(|v| v.image.as_ref()),
                });
            }
        }
        Some(m) => {
            for s in m.drawn.items.iter().filter(|s| s.pose.alpha > 0.0) {
                let Elem::Icon(key) = &s.elem else { continue };
                // The list's picture when the icon is still in it (it may have changed), else the one it left with.
                let image = icons
                    .iter()
                    .find(|v| v.key == *key)
                    .and_then(|v| v.image.as_ref())
                    .or_else(|| m.pictures.get(key));
                if let Some(q) = quads.get_mut(s.slot) {
                    *q = Some(IconQuad {
                        rect: box_of(s),
                        opacity: s.pose.alpha,
                        image,
                    });
                }
            }
        }
    }
    quads
}

/// Puts the tray icons' pictures in their quads (an icon without a picture is a dim disc) and takes the quads and images of
/// the slots that are not drawn any more away. A picture is uploaded again only when its hash changed.
pub(super) fn tray_icon_quads(
    glass: &mut GlassWindow,
    frame: &Frame,
    tray: TrayPaint<'_>,
    colour: [f32; 4],
) {
    let TrayPaint {
        icons,
        uploaded,
        motion,
    } = tray;
    uploaded.resize(MAX_SLOTS, 0);
    let quads = icon_quads(frame, icons, motion.as_ref());
    for (n, (held, q)) in uploaded.iter_mut().zip(quads).enumerate() {
        let (image, quad) = (IMAGE_TRAY_ICON + n, QUAD_TRAY_ICON + n);
        let Some(IconQuad {
            rect,
            opacity,
            image: picture,
        }) = q
        else {
            glass.clear_quad(quad);
            if *held != 0 {
                glass.clear_image(image);
                *held = 0;
            }
            continue;
        };
        let spec = match picture {
            Some(img) => {
                if *held != img.hash {
                    match glass.set_image(image, &img.rgba, img.w, img.h, Alpha::Straight) {
                        Ok(()) => *held = img.hash,
                        Err(e) => log::warn!("top bar tray icon {n}: {e}"),
                    }
                }
                // White fill: the picture's own colours (the quad's fill tints the texel).
                QuadSpec {
                    z: Z_ICON,
                    rect,
                    radius: 0.0,
                    fill: Fill::Solid([1.0; 4]),
                    image: Some(image),
                    opacity,
                }
            }
            None => QuadSpec {
                z: Z_ICON,
                rect,
                radius: rect.w / 2.0,
                fill: Fill::Solid([colour[0], colour[1], colour[2], 0.35]),
                image: None,
                opacity,
            },
        };
        glass.set_quad(quad, spec);
    }
}

/// The chevron turned `a` of the way from `‹` (0) to `›` (1): the one it points to, as wide as the turn leaves it (it is
/// edge-on in the middle), around its centre.
fn turned(r: crate::bar::Rect, a: f32) -> GlyphBox {
    let side = r.width() as f32;
    let w = (side * (1.0 - 2.0 * a).abs()).max(0.5);
    GlyphBox {
        rect: RectF {
            x: (r.left + r.right) as f32 / 2.0 - w / 2.0,
            y: r.top as f32,
            w,
            h: r.height() as f32,
        },
        px: r.width().max(1) as u32,
        opacity: 1.0,
    }
}

/// The "more" item while the row moves: where the run has it.
fn more_box(drawn: &Drawn) -> Option<GlyphBox> {
    let s = drawn.items.iter().find(|s| s.elem == Elem::More)?;
    (s.pose.alpha > 0.0).then(|| GlyphBox {
        rect: box_of(s),
        px: s.side.max(1.0) as u32,
        opacity: s.pose.alpha,
    })
}

/// The tray chevron and the "more" item.
pub(super) fn paint_tray_glyphs(
    glass: &mut GlassWindow,
    frame: &Frame,
    glyphs: &mut GlyphPx,
    colours: &Colours<'_>,
    motion: Option<&Drawn>,
) {
    // The tray chevron points left while the icons are hidden ("show") and right while they are shown ("hide"): another
    // direction is rasterised again at the same size. While the row is shown or hidden it turns (see `turned`). The "more"
    // item is a chevron pointing down (the popover opens under it).
    let (colour, glyph_shadow) = glyph_colours(colours, Item::Tray);
    let (chevron, chevron_box) = match motion {
        None => (
            if frame.tray_open {
                Glyph::ChevronRight
            } else {
                Glyph::ChevronLeft
            },
            frame.tray.map(GlyphBox::of),
        ),
        Some(d) => (
            if d.chevron < 0.5 {
                Glyph::ChevronLeft
            } else {
                Glyph::ChevronRight
            },
            frame.tray.map(|r| turned(r, d.chevron)),
        ),
    };
    if glyphs.tray_glyph != Some(chevron) {
        glyphs.tray = 0;
        glyphs.tray_glyph = Some(chevron);
    }
    glyph_quads_at(
        glass,
        chevron,
        chevron_box,
        (IMAGE_TRAY, QUAD_TRAY, QUAD_TRAY_SHADOW),
        &mut glyphs.tray,
        colour,
        glyph_shadow,
    );
    // The "more" item and the icons have no glass plate: they take the ink the bar's own backdrop asks for.
    let (more_colour, more_shadow) = glyph_colours(colours, Item::TrayMore);
    let more = match motion {
        None => frame.tray_more.map(GlyphBox::of),
        Some(d) => more_box(d),
    };
    glyph_quads_at(
        glass,
        Glyph::ChevronDown,
        more,
        (IMAGE_MORE, QUAD_MORE, QUAD_MORE_SHADOW),
        &mut glyphs.more,
        more_colour,
        more_shadow,
    );
}
