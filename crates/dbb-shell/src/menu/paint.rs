//! A menu level's content in a `GlassWindow`: the glass piece, the hover plate, the separator lines, the glyphs and
//! the text (docs/visual-design.md 3). The window keeps what was set and only redraws what changed, so painting again
//! after every hover is cheap; this file only has to say where each thing lives (its slots) and in what colour.
//!
//! Slots (each kind has its own slot space): quad 0 is the hover plate, row `r` owns quads `1 + 3r ..= 3 + 3r` (lead
//! icon, chevron, separator line) and text slots `2r` (label or header) and `2r + 1` (hint). Images: one per glyph at
//! the lead size (`glyph_slot`), one for the chevron, and one per row for the icon of an image row (`row_image_slot`).

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use dbb_glass::{Alpha, Fill, RectF};
use dbb_win::glyph::{self, Glyph};

use super::layout::{IRect, Lead, LevelLayout, RowBox, RowKind, TextBox};
use super::model::Row;
use super::style::{self, px, Palette};
use crate::apps::icons::{IconImage, IconKey};
use crate::glass_window::{GlassWindow, QuadSpec, TextSpec};

const Z_PLATE: i32 = 100;
const Z_LINE: i32 = 110;
const Z_ICON: i32 = 120;
const Z_TEXT: i32 = 130;
/// The image slot of the chevron (the glyph slots are below `Glyph::ALL.len()`).
const CHEVRON_IMAGE: usize = Glyph::ALL.len();

/// Where an image row's icon comes from: the pixels of `key` when the cache has them, `None` while they are not there
/// yet (the row's placeholder glyph is drawn).
pub type IconSource = fn(&IconKey) -> Option<Arc<IconImage>>;

/// The app's shared icon cache (`apps::icons::shared`): a key it has comes back at once, one it has not starts its request
/// and the row keeps its placeholder until `WM_APP_ICONS` makes the menu draw again. The cache is busy only while the
/// app pumps it, never while a menu paints: a busy one just shows the placeholder.
pub fn shared_icons(key: &IconKey) -> Option<Arc<IconImage>> {
    let cache = crate::apps::icons::shared();
    let mut cache = cache.try_borrow_mut().ok()?;
    cache.get_key(key)
}

/// The image slot of the icon of row `row` (after the glyph slots and the chevron).
fn row_image_slot(row: usize) -> usize {
    CHEVRON_IMAGE + 1 + row
}

#[derive(Clone, Copy)]
enum Part {
    Lead = 0,
    Chevron = 1,
    Line = 2,
}

fn quad_slot(row: usize, part: Part) -> usize {
    1 + row * 3 + part as usize
}

fn text_slot(row: usize, hint: bool) -> usize {
    row * 2 + usize::from(hint)
}

fn glyph_slot(g: Glyph) -> usize {
    Glyph::ALL.iter().position(|x| *x == g).unwrap_or(0)
}

/// Paints the levels of one menu. Keeps the rasterised glyphs and what was uploaded to which window.
#[derive(Default)]
pub struct Painter {
    glyphs: HashMap<(Glyph, i32), Vec<u8>>,
    /// `(level, image slot)` pairs already set in their window.
    uploaded: HashSet<(usize, usize)>,
    /// Rows painted per level, so rows that went away are cleared.
    painted: Vec<usize>,
}

fn shifted(r: IRect, origin: [f32; 2]) -> RectF {
    RectF {
        x: origin[0] + r.x as f32,
        y: origin[1] + r.y as f32,
        w: r.w as f32,
        h: r.h as f32,
    }
}

impl Painter {
    /// Puts level `level` of the menu into `win`: `rows` are its model rows, `layout` their boxes, `glass` the glass
    /// rectangle in window pixels, `selected` the lit row, `pressed` a button is down on it.
    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &mut self,
        win: &mut GlassWindow,
        level: usize,
        rows: &[Row],
        layout: &LevelLayout,
        selected: Option<usize>,
        pressed: bool,
        glass: RectF,
        pal: &Palette,
        dpi: u32,
        icons: IconSource,
    ) {
        let origin = [glass.x, glass.y];
        let styles = style::styles(dpi);
        win.set_glass(0, glass, px(style::RADIUS, dpi) as f32);

        plate(win, layout, selected, pressed, origin, pal, dpi);

        for rb in &layout.rows {
            let i = rb.row;
            let Some(row) = rows.get(i) else { continue };
            let lit = selected == Some(i) && rb.selectable;
            match row {
                Row::Item {
                    label,
                    shortcut,
                    enabled,
                    image,
                    ..
                } => {
                    let icon = image.as_ref().and_then(icons);
                    self.item_row(
                        win,
                        level,
                        rb,
                        (label, shortcut, icon.as_deref()),
                        *enabled,
                        lit,
                        origin,
                        &styles,
                        pal,
                    )
                }
                Row::Header(t) => header_row(win, rb, t, origin, &styles, pal),
                Row::Separator => separator_row(win, rb, origin, pal, dpi),
            }
        }

        self.clear_stale(win, level, layout.rows.len());
    }

    /// The row of an item: leading icon, chevron, label and hint. `content` is its label, its shortcut and the cache
    /// icon of an image row.
    #[allow(clippy::too_many_arguments)]
    fn item_row(
        &mut self,
        win: &mut GlassWindow,
        level: usize,
        rb: &RowBox,
        content: (&str, &Option<String>, Option<&IconImage>),
        enabled: bool,
        lit: bool,
        origin: [f32; 2],
        styles: &style::Styles,
        pal: &Palette,
    ) {
        let i = rb.row;
        let (label, shortcut, icon) = content;
        let ink = if !enabled {
            pal.disabled
        } else if lit {
            pal.plate_text
        } else {
            pal.text
        };
        let dim = if !enabled {
            pal.disabled
        } else if lit {
            pal.plate_text
        } else {
            pal.dim
        };
        self.item_icons(win, level, rb, icon, origin, (ink, dim), enabled);
        win.clear_quad(quad_slot(i, Part::Line));
        text(
            win,
            text_slot(i, false),
            label,
            styles.label,
            rb.label,
            origin,
            ink,
        );
        match (shortcut, rb.hint) {
            (Some(s), Some(b)) => text(
                win,
                text_slot(i, true),
                s,
                styles.hint,
                Some(b),
                origin,
                dim,
            ),
            _ => win.clear_text(text_slot(i, true)),
        }
    }

    /// The leading icon and the chevron of an item row: the glyph in the first colour of `colours` (`ink`) or the cache
    /// `icon` as it is, and the chevron in the second (`dim`).
    #[allow(clippy::too_many_arguments)]
    fn item_icons(
        &mut self,
        win: &mut GlassWindow,
        level: usize,
        rb: &RowBox,
        icon: Option<&IconImage>,
        origin: [f32; 2],
        colours: ([f32; 4], [f32; 4]),
        enabled: bool,
    ) {
        let i = rb.row;
        let (ink, dim) = colours;
        // The leading icon: the cache's, or a glyph.
        let drawn = match (rb.lead, icon) {
            (Lead::Image(_), Some(im)) => cache_icon(win, rb, im, origin, enabled),
            _ => false,
        };
        if !drawn {
            let lead_glyph = match rb.lead {
                Lead::None => None,
                Lead::Check => Some(Glyph::Check),
                Lead::Glyph(g) | Lead::Image(g) => Some(g),
            };
            match lead_glyph {
                Some(g) => {
                    if matches!(rb.lead, Lead::Image(_)) {
                        win.clear_image(row_image_slot(i));
                    }
                    let size = rb.lead_rect.w;
                    self.image(win, level, glyph_slot(g), g, size);
                    win.set_quad(
                        quad_slot(i, Part::Lead),
                        icon_quad(shifted(rb.lead_rect, origin), glyph_slot(g), ink),
                    );
                }
                None => win.clear_quad(quad_slot(i, Part::Lead)),
            }
        }
        // The chevron.
        match rb.chevron {
            Some(c) => {
                self.image(win, level, CHEVRON_IMAGE, Glyph::ChevronRight, c.w);
                win.set_quad(
                    quad_slot(i, Part::Chevron),
                    icon_quad(shifted(c, origin), CHEVRON_IMAGE, dim),
                );
            }
            None => win.clear_quad(quad_slot(i, Part::Chevron)),
        }
    }

    /// Rows of an earlier, longer content of this window: clears them, and keeps `count` as the rows painted.
    fn clear_stale(&mut self, win: &mut GlassWindow, level: usize, count: usize) {
        if self.painted.len() <= level {
            self.painted.resize(level + 1, 0);
        }
        for i in count..self.painted[level] {
            for part in [Part::Lead, Part::Chevron, Part::Line] {
                win.clear_quad(quad_slot(i, part));
            }
            win.clear_image(row_image_slot(i));
            win.clear_text(text_slot(i, false));
            win.clear_text(text_slot(i, true));
        }
        self.painted[level] = count;
    }

    /// Sets glyph `g` as image `slot` of level `level`'s window, once.
    fn image(&mut self, win: &mut GlassWindow, level: usize, slot: usize, g: Glyph, size: i32) {
        if self.uploaded.contains(&(level, slot)) {
            return;
        }
        let size = size.max(1);
        let rgba = self.glyphs.entry((g, size)).or_insert_with(|| {
            glyph::rasterize(g, size as u32)
                .map(|i| i.rgba)
                .unwrap_or_default()
        });
        if rgba.is_empty() {
            return;
        }
        match win.set_image(slot, rgba, size as u32, size as u32, Alpha::Straight) {
            Ok(_) => {
                self.uploaded.insert((level, slot));
            }
            Err(e) => log::warn!("menu: glyph {g:?}: {e}"),
        }
    }
}

/// Draws the cache icon `im` as it is (full colour, centred in the lead box) as the leading icon of the row; `false`
/// when the window refuses the pixels (the glyph is drawn instead).
fn cache_icon(
    win: &mut GlassWindow,
    rb: &RowBox,
    im: &IconImage,
    origin: [f32; 2],
    enabled: bool,
) -> bool {
    let slot = row_image_slot(rb.row);
    if let Err(e) = win.set_image(slot, &im.rgba, im.w, im.h, Alpha::Premultiplied) {
        log::warn!("menu: row icon: {e}");
        return false;
    }
    let lead = rb.lead_rect;
    let (w, h) = (im.w as i32, im.h as i32);
    let at = IRect {
        x: lead.x + (lead.w - w) / 2,
        y: lead.y + (lead.h - h) / 2,
        w,
        h,
    };
    let mut quad = icon_quad(shifted(at, origin), slot, [1.0; 4]);
    quad.opacity = if enabled { 1.0 } else { 0.5 };
    win.set_quad(quad_slot(rb.row, Part::Lead), quad);
    true
}

/// The hover plate: under the selected row when it can be selected, cleared otherwise.
fn plate(
    win: &mut GlassWindow,
    layout: &LevelLayout,
    selected: Option<usize>,
    pressed: bool,
    origin: [f32; 2],
    pal: &Palette,
    dpi: u32,
) {
    match selected
        .and_then(|s| layout.row(s))
        .filter(|r| r.selectable)
    {
        Some(r) => win.set_quad(
            0,
            QuadSpec {
                z: Z_PLATE,
                rect: shifted(r.rect, origin),
                radius: px(style::ROW_RADIUS, dpi) as f32,
                fill: Fill::Solid(pal.plate_of(pressed)),
                image: None,
                opacity: 1.0,
            },
        ),
        None => win.clear_quad(0),
    }
}

/// The row of a header: its text only.
fn header_row(
    win: &mut GlassWindow,
    rb: &RowBox,
    t: &str,
    origin: [f32; 2],
    styles: &style::Styles,
    pal: &Palette,
) {
    let i = rb.row;
    win.clear_quad(quad_slot(i, Part::Lead));
    win.clear_quad(quad_slot(i, Part::Chevron));
    win.clear_quad(quad_slot(i, Part::Line));
    win.clear_text(text_slot(i, true));
    text(
        win,
        text_slot(i, false),
        t,
        styles.header,
        rb.label,
        origin,
        pal.dim,
    );
}

/// The row of a separator: its line only.
fn separator_row(win: &mut GlassWindow, rb: &RowBox, origin: [f32; 2], pal: &Palette, dpi: u32) {
    let i = rb.row;
    win.clear_quad(quad_slot(i, Part::Lead));
    win.clear_quad(quad_slot(i, Part::Chevron));
    win.clear_text(text_slot(i, false));
    win.clear_text(text_slot(i, true));
    debug_assert_eq!(rb.kind, RowKind::Separator);
    let inset = px(style::ROW_PAD_X, dpi);
    let line = IRect {
        x: rb.rect.x + inset,
        y: rb.rect.y + rb.rect.h / 2,
        w: rb.rect.w - 2 * inset,
        h: px(1, dpi).max(1),
    };
    win.set_quad(
        quad_slot(i, Part::Line),
        QuadSpec {
            z: Z_LINE,
            rect: shifted(line, origin),
            radius: 0.0,
            fill: Fill::Solid(pal.separator),
            image: None,
            opacity: 1.0,
        },
    );
}

fn icon_quad(rect: RectF, image_slot: usize, colour: [f32; 4]) -> QuadSpec {
    QuadSpec {
        z: Z_ICON,
        rect,
        radius: 0.0,
        fill: Fill::Solid(colour),
        image: Some(image_slot),
        opacity: 1.0,
    }
}

fn text(
    win: &mut GlassWindow,
    slot: usize,
    s: &str,
    style: dbb_win::text::TextStyle,
    at: Option<TextBox>,
    origin: [f32; 2],
    colour: [f32; 4],
) {
    let Some(at) = at.filter(|_| !s.is_empty()) else {
        win.clear_text(slot);
        return;
    };
    let spec = TextSpec {
        text: s,
        style: style.with_max_width(at.max_width),
        origin: [origin[0] + at.origin[0], origin[1] + at.origin[1]],
        colour,
        z: Z_TEXT,
        opacity: 1.0,
        shadow_colour: [0.0; 4],
    };
    if win.set_text(slot, &spec).is_err() {
        win.clear_text(slot);
    }
}

#[cfg(test)]
mod tests;
