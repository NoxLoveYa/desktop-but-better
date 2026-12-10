//! Drawing the stack popover: header, thumbnails with their names, the footer, and the texts that are pure.

use std::sync::Arc;

use dbb_glass::{Alpha, Fill, RectF};
use dbb_win::text::TextStyle;

use super::layout::Footer;
use super::{Contents, Stack};
use crate::apps::icons::{self, IconImage};
use crate::glass_window::{GlassWindow, QuadSpec};
use crate::menu::style::{self, px};
use crate::popover::{put_text, IRect, Measurer, Z_ICON, Z_MARK, Z_PLATE};

pub(super) const LINK_TEXT: &str = "Open in Explorer";
const EMPTY_TEXT: &str = "No items";
const UNAVAILABLE_TEXT: &str = "Folder not available";

// Slots of the window's content model.
const QUAD_PLATE: usize = 0;
const QUAD_SEP_TOP: usize = 1;
const QUAD_SEP_BOTTOM: usize = 2;
const QUAD_THUMB: usize = 3; // MAX_ITEMS slots
const TEXT_HEADER: usize = 0;
const TEXT_LINK: usize = 1;
const TEXT_MORE: usize = 2;
const TEXT_BODY: usize = 3;
const TEXT_NAME: usize = 4; // two per item

/// What a cell shows when its item has no thumbnail of its own.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Fallback<'a> {
    /// The shell's generic folder icon.
    Folder,
    /// The icon of the file type `ext`.
    Type(&'a str),
    /// A file with no extension: nothing.
    Blank,
}

/// The fallback of an item without a thumbnail. A directory gets the generic folder icon, never one read from the item
/// (a cloud folder has no cached thumbnail and its icon is not fetched, which left a blank cell); a file gets its
/// type's icon.
pub(super) fn fallback_icon(dir: bool, ext: Option<&str>) -> Fallback<'_> {
    match (dir, ext) {
        (true, _) => Fallback::Folder,
        (false, Some(ext)) => Fallback::Type(ext),
        (false, None) => Fallback::Blank,
    }
}

/// "N more" for the items the grid does not show: `shown` of `total` are on it. `None` when the folder holds no more
/// (or its size is not known).
pub fn more_text(shown: usize, total: Option<usize>) -> Option<String> {
    total
        .filter(|t| *t > shown)
        .map(|t| format!("{} more", t - shown))
}

/// The two lines of a name in boxes `max_w` wide, from `width` (the measured width of a text). A name that fits is one
/// line; a longer one breaks after the last space, dash, dot or underscore that is past the middle of the first line,
/// else where the first line is full. The second line is cut with an ellipsis when it is drawn.
pub fn split_name(name: &str, max_w: i32, width: &dyn Fn(&str) -> i32) -> [String; 2] {
    if width(name) <= max_w {
        return [name.to_owned(), String::new()];
    }
    let chars: Vec<char> = name.chars().collect();
    let head = |k: usize| chars[..k].iter().collect::<String>();
    // The most characters that fit on the first line (at least one, so the loop always moves on).
    let (mut lo, mut hi) = (1, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if width(&head(mid)) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let at = chars[..lo]
        .iter()
        .rposition(|c| matches!(c, ' ' | '-' | '_' | '.'))
        .map(|p| p + 1)
        .filter(|p| *p > lo / 2 && *p < chars.len())
        .unwrap_or(lo);
    [
        head(at).trim_end().to_owned(),
        chars[at..]
            .iter()
            .collect::<String>()
            .trim_start()
            .to_owned(),
    ]
}

/// The widths of the footer's texts, for the layout.
pub(super) fn footer_of(
    contents: &Contents,
    shown: usize,
    measure: Measurer,
    dpi: u32,
) -> Option<Footer> {
    if matches!(contents, Contents::Unavailable) {
        return None;
    }
    let label = style::styles(dpi).label;
    let total = match contents {
        Contents::Listed(l) => l.total,
        _ => None,
    };
    Some(Footer {
        link: measure(LINK_TEXT, &label).0,
        more: more_text(shown, total).map_or(0, |t| measure(&t, &label).0),
    })
}

/// A solid-filled quad.
fn solid(z: i32, rect: RectF, radius: f32, fill: [f32; 4], image: Option<usize>) -> QuadSpec {
    QuadSpec {
        z,
        rect,
        radius,
        fill: Fill::Solid(fill),
        image,
        opacity: 1.0,
    }
}

/// `w` x `h` scaled down to fit a `side` x `side` box (never up), centred in `boxed`.
fn fitted(boxed: IRect, w: u32, h: u32) -> IRect {
    let side = boxed.w.max(1) as f32;
    let scale = (side / w.max(1) as f32)
        .min(side / h.max(1) as f32)
        .min(1.0);
    let (fw, fh) = (
        (w as f32 * scale).round() as i32,
        (h as f32 * scale).round() as i32,
    );
    IRect {
        x: boxed.x + (boxed.w - fw) / 2,
        y: boxed.y + (boxed.h - fh) / 2,
        w: fw,
        h: fh,
    }
}

impl Stack {
    /// The whole popover into `win`: `origin` is the glass's top-left in window pixels.
    pub(super) fn paint_all(
        &mut self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) {
        self.paint_chrome(win, origin, pal);
        self.paint_plate(win, origin, pal);
        self.paint_cells(win, origin, pal);
        self.paint_footer(win, origin, pal);
        self.paint_body(win, origin, pal);
    }

    /// The header and the lines under it and over the footer.
    fn paint_chrome(&self, win: &mut GlassWindow, origin: [f32; 2], pal: &style::Palette) {
        let dpi = self.dpi;
        let inset = px(style::ROW_PAD_X, dpi);
        let label = TextStyle::semibold(px(style::LABEL_PX as i32, dpi).max(1) as u32);
        let h = self.layout.header;
        let text_h = (self.measure)("0", &label).1;
        put_text(
            win,
            TEXT_HEADER,
            &self.name,
            label.with_max_width((h.w - 2 * inset).max(1) as u32),
            [
                origin[0] + (h.x + inset) as f32,
                origin[1] + h.y as f32 + (h.h - text_h) as f32 / 2.0,
            ],
            pal.text,
        );
        for (slot, sep, on) in [
            (QUAD_SEP_TOP, self.layout.sep_top, true),
            (
                QUAD_SEP_BOTTOM,
                self.layout.sep_bottom,
                self.layout.has_footer,
            ),
        ] {
            if !on {
                win.clear_quad(slot);
                continue;
            }
            let line = IRect {
                x: sep.x + inset,
                y: sep.y + sep.h / 2,
                w: sep.w - 2 * inset,
                h: px(1, dpi).max(1),
            };
            win.set_quad(
                slot,
                solid(Z_MARK, line.shifted(origin), 0.0, pal.separator, None),
            );
        }
    }

    /// The plate under the lit item or footer link.
    fn paint_plate(&self, win: &mut GlassWindow, origin: [f32; 2], pal: &style::Palette) {
        let rect = match self.lit() {
            Some(super::input::Focus::Item(i)) => self.layout.cells.get(i).copied(),
            Some(super::input::Focus::Footer) => Some(self.layout.link),
            None => None,
        };
        let Some(rect) = rect else {
            win.clear_quad(QUAD_PLATE);
            return;
        };
        let pressed = self
            .press
            .is_some_and(|p| p.primary && Some(p.target) == self.hover);
        win.set_quad(
            QUAD_PLATE,
            solid(
                Z_PLATE,
                rect.shifted(origin),
                px(style::ROW_RADIUS, self.dpi) as f32,
                pal.plate_of(pressed),
                None,
            ),
        );
    }

    /// The thumbnails and names of the items; the slots of items that went are cleared.
    fn paint_cells(&mut self, win: &mut GlassWindow, origin: [f32; 2], pal: &style::Palette) {
        let n = self.entries().len();
        self.images.resize(n, None);
        let side = px(super::layout::THUMB, self.dpi).max(1) as u32;
        let name_style = style::styles(self.dpi).hint;
        let line_h = (self.measure)("0", &name_style).1;
        for i in 0..n {
            let image = self.cell_image(i, side);
            self.put_thumb(win, i, image, origin);
            let name = self.layout.name(i);
            let style = name_style.with_max_width(name.w.max(1) as u32);
            for (k, line) in self.names[i].iter().enumerate() {
                let size = (self.measure)(line, &style);
                let at = [
                    origin[0] + (name.x + (name.w - size.0) / 2) as f32,
                    origin[1] + (name.y + k as i32 * line_h) as f32,
                ];
                put_text(win, TEXT_NAME + 2 * i + k, line, style, at, pal.text);
            }
        }
        for i in n..self.drawn {
            win.clear_quad(QUAD_THUMB + i);
            win.clear_image(i);
            win.clear_text(TEXT_NAME + 2 * i);
            win.clear_text(TEXT_NAME + 2 * i + 1);
        }
        self.drawn = n;
    }

    /// The picture of item `i`: its thumbnail from the popover's own cache, else (a file) its type's icon from the shared one.
    fn cell_image(&mut self, i: usize, side: u32) -> Option<Arc<IconImage>> {
        let e = &self.entries()[i];
        let (path, modified, cloud, dir) = (
            e.path.clone(),
            e.modified,
            e.is_cloud_placeholder(),
            e.is_dir,
        );
        let own = self.cache.as_mut()?.get_thumb(&path, side, modified, cloud);
        if own.is_some() {
            return own;
        }
        let ext = path.extension().and_then(|e| e.to_str());
        match fallback_icon(dir, ext) {
            Fallback::Folder => icons::shared().borrow_mut().get_folder(side),
            Fallback::Type(ext) => icons::shared().borrow_mut().get_type(ext, side),
            Fallback::Blank => None,
        }
    }

    /// Item `i`'s picture (or none) in its image slot and quad.
    fn put_thumb(
        &mut self,
        win: &mut GlassWindow,
        i: usize,
        image: Option<Arc<IconImage>>,
        origin: [f32; 2],
    ) {
        let same = match (&image, &self.images[i]) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            match &image {
                Some(img) => {
                    if let Err(e) = win.set_image(i, &img.rgba, img.w, img.h, Alpha::Premultiplied)
                    {
                        log::warn!("stack popover: picture of item {i}: {e}");
                    }
                }
                None => win.clear_image(i),
            }
            self.images[i] = image.clone();
        }
        match image {
            Some(img) => {
                let rect = fitted(self.layout.thumb(i), img.w, img.h).shifted(origin);
                win.set_quad(QUAD_THUMB + i, solid(Z_ICON, rect, 0.0, [1.0; 4], Some(i)));
            }
            None => win.clear_quad(QUAD_THUMB + i),
        }
    }

    /// The footer: the link on the left, "N more" at the right end.
    fn paint_footer(&self, win: &mut GlassWindow, origin: [f32; 2], pal: &style::Palette) {
        if !self.layout.has_footer {
            win.clear_text(TEXT_LINK);
            win.clear_text(TEXT_MORE);
            return;
        }
        let inset = px(style::ROW_PAD_X, self.dpi);
        let label = style::styles(self.dpi).label;
        let text_h = (self.measure)("0", &label).1;
        let f = self.layout.footer;
        let y = origin[1] + f.y as f32 + (f.h - text_h) as f32 / 2.0;
        let on_plate = self.lit() == Some(super::input::Focus::Footer);
        let ink = if on_plate { pal.plate_text } else { pal.text };
        let at = |x: i32| [origin[0] + x as f32, y];
        put_text(
            win,
            TEXT_LINK,
            LINK_TEXT,
            label,
            at(self.layout.link.x + inset),
            ink,
        );
        let more = match &self.contents {
            Contents::Listed(l) => more_text(l.entries.len(), l.total),
            _ => None,
        };
        put_text(
            win,
            TEXT_MORE,
            more.as_deref().unwrap_or(""),
            label,
            at(self.layout.more.x),
            pal.dim,
        );
    }

    /// "No items" or "Folder not available" in the middle of the body (nothing while the first listing is on its way).
    fn paint_body(&self, win: &mut GlassWindow, origin: [f32; 2], pal: &style::Palette) {
        let text = match &self.contents {
            Contents::Listed(l) if l.entries.is_empty() => EMPTY_TEXT,
            Contents::Unavailable => UNAVAILABLE_TEXT,
            _ => "",
        };
        let label = style::styles(self.dpi).label;
        let size = (self.measure)(text, &label);
        let b = self.layout.body;
        let at = [
            origin[0] + (b.x + (b.w - size.0) / 2) as f32,
            origin[1] + (b.y + (b.h - size.1) / 2) as f32,
        ];
        put_text(win, TEXT_BODY, text, label, at, pal.dim);
    }
}
