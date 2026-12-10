//! Painting the panel into its `GlassWindow` (`docs/start-launcher.md` 8.1, 8.2). Everything is set from the session's
//! `View` and the layout, every time; the window keeps what it was given and redraws only what changed, so painting again
//! after a hover costs a comparison. This file owns the slot map and the small drawing helpers; the parts are in
//! `field`, `list`, `grid` and `footer`, and the menu level is `menus`.
//!
//! **Slots.** Quads, images and text each have their own slot numbers; a text takes one image slot and one quad slot of
//! the same id. Rows and tiles are numbered by their place on screen, not by their row number, so a scroll or a keystroke
//! rewrites the same slots and what is not shown any more is cleared (`Painted`).
//!
//! **Glass rules (§8.2.2).** At the first paint of an open the glass sprite is pinned at the maximum size and the scheme
//! hold is switched on; every paint sets the glass at its current height, with no animation of the height.

mod field;
mod footer;
mod grid;
mod list;
mod metrics;
mod note;
mod surface;

use std::collections::{HashMap, HashSet};

use dbb_glass::{Alpha, Fill, RectF};
use dbb_launcher::layout::{Geometry, RectI};
use dbb_launcher::view::{Focus, View};
use dbb_win::glyph::{self, Glyph};
use dbb_win::text::TextStyle;

pub(super) use surface::{IconSource, SharedIcons, Surface};

use super::drag::TilePlace;
use super::texts::Texts;
use crate::glass_window::QuadSpec;
use crate::menu::style::Palette;
pub(super) use metrics::{px, QUERY_PX, ROW_PAD, TITLE_PX};

// Stacking above the glass (content uses 100 and up).
pub(super) const Z_PLATE: i32 = 100;
pub(super) const Z_ICON: i32 = 120;
pub(super) const Z_TEXT: i32 = 130;
pub(super) const Z_CARET: i32 = 140;
pub(super) const Z_LIFTED: i32 = 150;

// Quad slots.
pub(super) const Q_PLATE: usize = 0;
pub(super) const Q_SELECTION: usize = 1;
pub(super) const Q_CARET: usize = 2;
pub(super) const Q_DOT: usize = 3;
pub(super) const Q_MAGNIFIER: usize = 4;
pub(super) const Q_DISC: usize = 5;
pub(super) const Q_START: usize = 6;
pub(super) const Q_POWER: usize = 7;
pub(super) const Q_ROW_ICON: usize = 16;
pub(super) const Q_TILE_ICON: usize = 64;
/// Quad slots from here are the text quads (`Q_TEXT + text id`).
pub(super) const Q_TEXT: usize = 128;

// Image slots: the glyphs first (one per glyph and pixel size, in the order they are first drawn), then the icons by
// place, then the texts.
pub(super) const I_ROW_ICON: usize = 100;
pub(super) const I_TILE_ICON: usize = 160;
pub(super) const I_TEXT: usize = 256;

// Text ids.
pub(super) const T_QUERY: usize = 0;
pub(super) const T_PLACEHOLDER: usize = 1;
pub(super) const T_NAME: usize = 2;
pub(super) const T_INITIALS: usize = 3;
pub(super) const T_HINT: usize = 4;
pub(super) const T_NOTE: usize = 5;
pub(super) const T_HEADER: usize = 8;
pub(super) const T_ROW: usize = 16;
/// Texts of one row: title, second text, kind label, the Enter hint.
pub(super) const ROW_TEXTS: usize = 4;
pub(super) const T_TILE: usize = 128;
pub(super) const T_MENU: usize = 160;
/// Most rows, headers, tiles and menu items painted at once (more than any layout gives).
pub(super) const MAX_ROWS: usize = 24;
pub(super) const MAX_HEADERS: usize = 8;
pub(super) const MAX_TILES: usize = 18;
pub(super) const MAX_MENU: usize = 24;

/// What one paint needs besides the window.
pub(in crate::launcher::panel) struct Cx<'a> {
    pub view: &'a View,
    pub geo: &'a Geometry,
    pub pal: Palette,
    pub dpi: u32,
    /// Screen pixels to window pixels: add this.
    pub shift: [f32; 2],
    /// Opacity of everything above the glass (the motion).
    pub fade: f32,
    /// Byte offset of the first visible character of the query.
    pub text_start: usize,
    /// The caret's rectangle, `None` while it is off (blink).
    pub caret: Option<RectI>,
    /// The selected part of the visible query text: its left and right edges in pixels from the text's left.
    pub selection: Option<(i32, i32)>,
    pub tiles: &'a [TilePlace],
    /// The control the button is down on.
    pub pressed: Option<Focus>,
    /// The menu item the button is down on.
    pub menu_pressed: Option<usize>,
    /// Paths of folders among the files shown (their icon is the folder glyph).
    pub folders: &'a HashSet<String>,
}

impl Cx<'_> {
    /// A screen rectangle in window pixels.
    pub(super) fn rect(&self, r: RectI) -> RectF {
        RectF {
            x: r.left as f32 + self.shift[0],
            y: r.top as f32 + self.shift[1],
            w: r.width() as f32,
            h: r.height() as f32,
        }
    }

    pub(super) fn px(&self, design: i32) -> i32 {
        px(design, self.dpi)
    }
}

/// A quad that shows image `image` as it is (the shell's icons are in colour already).
pub(super) fn white_quad(rect: RectF, image: usize, z: i32, opacity: f32) -> QuadSpec {
    QuadSpec {
        z,
        rect,
        radius: 0.0,
        fill: Fill::Solid([1.0; 4]),
        image: Some(image),
        opacity,
    }
}

/// Which end of a text sits at the spot's x.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Align {
    Left,
    Right,
    Centre,
}

/// Where a text goes: `x` per `align`, vertically centred on `cy` (window pixels).
#[derive(Clone, Copy, Debug)]
pub(super) struct Spot {
    pub x: f32,
    pub cy: f32,
    pub align: Align,
}

impl Spot {
    pub(super) fn left(x: f32, cy: f32) -> Self {
        Self {
            x,
            cy,
            align: Align::Left,
        }
    }

    pub(super) fn right(x: f32, cy: f32) -> Self {
        Self {
            x,
            cy,
            align: Align::Right,
        }
    }

    pub(super) fn centre(x: f32, cy: f32) -> Self {
        Self {
            x,
            cy,
            align: Align::Centre,
        }
    }
}

/// How many of each part the last paint drew, so what is not drawn any more is cleared.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Painted {
    rows: usize,
    headers: usize,
    tiles: usize,
    menu: usize,
}

/// Draws a glyph at a pixel size (`glyph::rasterize`; a test gives its own).
type Rasterize = fn(Glyph, u32) -> Option<glyph::GlyphImage>;

pub(in crate::launcher::panel) struct Painter {
    /// The image slot (below `I_ROW_ICON`) a glyph at a pixel size was given to the window in.
    glyph_images: HashMap<(Glyph, u32), usize>,
    /// The glyphs at a size that could not be drawn: never tried again in this open.
    glyph_failed: HashSet<(Glyph, u32)>,
    rasterize: Rasterize,
    texts: Texts,
    painted: Painted,
}

impl Painter {
    pub(in crate::launcher::panel) fn new(texts: Texts) -> Self {
        Self {
            glyph_images: HashMap::new(),
            glyph_failed: HashSet::new(),
            rasterize: glyph::rasterize,
            texts,
            painted: Painted::default(),
        }
    }

    /// Draws the glyphs with `rasterize` from now on.
    #[cfg(test)]
    pub(in crate::launcher::panel) fn set_rasterize(&mut self, rasterize: Rasterize) {
        self.rasterize = rasterize;
    }

    /// The image slot of `glyph` at `size` px, once it was drawn.
    #[cfg(test)]
    pub(in crate::launcher::panel) fn glyph_image(&self, glyph: Glyph, size: u32) -> Option<usize> {
        self.glyph_images.get(&(glyph, size)).copied()
    }

    /// Puts the whole panel into `s`.
    pub(in crate::launcher::panel) fn paint(
        &mut self,
        s: &mut dyn Surface,
        icons: &mut dyn IconSource,
        cx: &Cx,
    ) {
        self.plate(s, cx);
        self.field(s, cx);
        let (rows, headers, tiles, menu) = if let Some(menu) = &cx.view.menu {
            self.clear_text(s, T_HINT);
            self.clear_text(s, T_NOTE);
            (0, 0, 0, self.menu(s, menu, cx))
        } else {
            let headers = self.headers(s, cx);
            let rows = self.rows(s, icons, cx);
            let tiles = self.grid(s, icons, cx);
            self.hint(s, cx);
            self.note(s, cx);
            (rows, headers, tiles, 0)
        };
        let now = Painted {
            rows,
            headers,
            tiles,
            menu,
        };
        self.clear_stale(s, now);
        self.painted = now;
        self.footer(s, cx);
    }

    /// The plate under the selected control: row, tile, footer item or menu item.
    fn plate(&mut self, s: &mut dyn Surface, cx: &Cx) {
        let pressed = |f: Focus| cx.pressed == Some(f);
        let spot = match (&cx.view.menu, cx.view.focus) {
            (Some(menu), _) => menu
                .selected
                .and_then(|i| cx.geo.menu_rects().get(i).copied())
                .map(|r| (r, cx.menu_pressed == menu.selected)),
            (None, Some(Focus::Row(i))) => cx.geo.row_rect(i).map(|r| (r, pressed(Focus::Row(i)))),
            (None, Some(f @ Focus::Tile(i))) => cx.geo.tile_rect(i).map(|r| (r, pressed(f))),
            (None, Some(f @ Focus::Footer(item))) => Some((cx.geo.footer_rect(item), pressed(f))),
            _ => None,
        };
        match spot {
            Some((r, down)) => {
                let colour = cx.pal.plate_of(down);
                self.rect_quad(
                    s,
                    Q_PLATE,
                    cx.rect(r),
                    cx.px(metrics::ROW_RADIUS),
                    colour,
                    Z_PLATE,
                    cx,
                );
            }
            None => s.clear_quad(Q_PLATE),
        }
    }

    /// Clears the slots of the parts that were drawn before and are not now.
    fn clear_stale(&mut self, s: &mut dyn Surface, now: Painted) {
        let was = self.painted;
        for k in now.rows..was.rows {
            s.clear_quad(Q_ROW_ICON + k);
            s.clear_image(I_ROW_ICON + k);
            for part in 0..ROW_TEXTS {
                self.clear_text(s, T_ROW + k * ROW_TEXTS + part);
            }
        }
        for h in now.headers..was.headers {
            self.clear_text(s, T_HEADER + h);
        }
        for i in now.tiles..was.tiles {
            s.clear_quad(Q_TILE_ICON + i);
            s.clear_image(I_TILE_ICON + i);
            self.clear_text(s, T_TILE + i);
        }
        for j in now.menu..was.menu {
            self.clear_text(s, T_MENU + j);
        }
    }

    /// A filled rounded rectangle.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn rect_quad(
        &mut self,
        s: &mut dyn Surface,
        slot: usize,
        rect: RectF,
        radius: i32,
        colour: [f32; 4],
        z: i32,
        cx: &Cx,
    ) {
        s.quad(
            slot,
            QuadSpec {
                z,
                rect,
                radius: radius as f32,
                fill: Fill::Solid(colour),
                image: None,
                opacity: cx.fade,
            },
        );
    }

    /// A glyph of `size` px in `colour`, quad `slot`, in the window rectangle `at`.
    pub(super) fn glyph(
        &mut self,
        s: &mut dyn Surface,
        (slot, g): (usize, Glyph),
        at: RectF,
        colour: [f32; 4],
        cx: &Cx,
    ) {
        let size = at.w.round().max(1.0) as u32;
        if self.glyph_failed.contains(&(g, size)) {
            s.clear_quad(slot);
            return;
        }
        let image = match self.glyph_images.get(&(g, size)) {
            Some(image) => *image,
            None => {
                // One image slot for each (glyph, size): the same glyph at two sizes never shares a raster.
                let image = self.glyph_images.len();
                let Some(rgba) = (self.rasterize)(g, size)
                    .map(|i| i.rgba)
                    .filter(|rgba| !rgba.is_empty())
                else {
                    // No quad of an earlier glyph stays in this slot, and the next frame does not try again.
                    log::warn!("launcher: a glyph could not be drawn");
                    self.glyph_failed.insert((g, size));
                    s.clear_quad(slot);
                    return;
                };
                if image >= I_ROW_ICON {
                    log::warn!("launcher: no image slot left for a glyph");
                    return;
                }
                s.image(image, &rgba, [size, size], Alpha::Straight);
                self.glyph_images.insert((g, size), image);
                image
            }
        };
        s.quad(
            slot,
            QuadSpec {
                z: Z_ICON,
                rect: at,
                radius: 0.0,
                fill: Fill::Solid(colour),
                image: Some(image),
                opacity: cx.fade,
            },
        );
    }

    /// `text` as text `id` placed by `spot` (window pixels). Its size, `None` when it shows nothing.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn text(
        &mut self,
        s: &mut dyn Surface,
        id: usize,
        text: &str,
        style: TextStyle,
        spot: Spot,
        colour: [f32; 4],
        cx: &Cx,
    ) -> Option<[u32; 2]> {
        let Some(raster) = self.texts.get(text, style) else {
            self.clear_text(s, id);
            return None;
        };
        let [w, h] = [raster.size[0] as f32, raster.size[1] as f32];
        let x = match spot.align {
            Align::Left => spot.x,
            Align::Right => spot.x - w,
            Align::Centre => spot.x - w / 2.0,
        };
        s.image(I_TEXT + id, &raster.rgba, raster.size, Alpha::Straight);
        s.quad(
            Q_TEXT + id,
            QuadSpec {
                z: Z_TEXT,
                rect: RectF {
                    x,
                    y: spot.cy - h / 2.0,
                    w,
                    h,
                },
                radius: 0.0,
                fill: Fill::Solid(colour),
                image: Some(I_TEXT + id),
                opacity: cx.fade,
            },
        );
        Some(raster.size)
    }

    pub(super) fn clear_text(&mut self, s: &mut dyn Surface, id: usize) {
        s.clear_quad(Q_TEXT + id);
        s.clear_image(I_TEXT + id);
    }
}

#[cfg(test)]
mod tests;
