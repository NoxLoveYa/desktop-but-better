//! Drawing the cards into a `GlassWindow`: the selected and hover plates, the app icon, the title, the close glyph, and
//! the big app icon of a card with no live thumbnail (docs/window-switching.md 2.4 and 3.4). The thumbnails themselves are
//! DWM's (`thumbs`); the glass under them is the popup's.
//!
//! The painter numbers its quads, images and texts from the bases of [`Slots`]; the caller keeps those ranges
//! ([`QUAD_SLOTS`], [`IMAGE_SLOTS`], [`TEXT_SLOTS`] long) for it. Setters only mark what changed, so painting again is
//! free; the icon cache is asked through a closure and a missing icon is a disc until the next paint finds it.

use std::sync::Arc;

use dbb_glass::{Alpha, Fill, RectF};
use dbb_win::{
    glyph::{self, Glyph},
    text::TextStyle,
};

use super::layout::{CardRects, CardsLayout, MAX_VISIBLE};
use crate::apps::icons::IconImage;
use crate::glass_window::{GlassWindow, QuadSpec};
use crate::menu::style::{self, Palette};
use crate::popover::{measure, put_text, IRect, Z_ICON, Z_MARK, Z_PLATE};

/// Quad slots a card uses: the plate, the icon, the big icon, the close glyph's plate and the close glyph.
const QUADS_PER_CARD: usize = 5;
const Q_PLATE: usize = 0;
const Q_ICON: usize = 1;
const Q_BIG: usize = 2;
const Q_CLOSE_PLATE: usize = 3;
const Q_CLOSE: usize = 4;

/// Quad slots the painter uses from [`Slots::quad`].
pub const QUAD_SLOTS: usize = MAX_VISIBLE * QUADS_PER_CARD;
/// Image slots: an icon and a big icon per card, then the close glyph shared by all.
pub const IMAGE_SLOTS: usize = MAX_VISIBLE * 2 + 1;
/// Text slots: the title of each card.
pub const TEXT_SLOTS: usize = MAX_VISIBLE;

/// Where in the window's slot numbering the painter works (so a popover's own pieces stay clear of it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slots {
    pub quad: usize,
    pub image: usize,
    pub text: usize,
}

impl Slots {
    fn quad(&self, k: usize, which: usize) -> usize {
        self.quad + k * QUADS_PER_CARD + which
    }

    fn icon_image(&self, k: usize) -> usize {
        self.image + k * 2
    }

    fn big_image(&self, k: usize) -> usize {
        self.image + k * 2 + 1
    }

    fn close_image(&self) -> usize {
        self.image + MAX_VISIBLE * 2
    }
}

/// What a card shows besides its icon.
#[derive(Clone, Copy, Debug)]
pub struct CardView<'a> {
    pub title: &'a str,
    /// No live thumbnail (`Thumbs::placeholder`): the app icon goes big in the thumbnail box.
    pub placeholder: bool,
}

/// The pointer and the selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    /// The selected (focused, or in front when the list opened) card: the pressed-strength plate and the close glyph.
    pub selected: Option<usize>,
    /// The card under the pointer: the hover plate and the close glyph.
    pub hover: Option<usize>,
    /// The pointer is on the close glyph of `hover`.
    pub hover_close: bool,
}

impl Marks {
    /// The plate under card `i`: `Some(true)` at pressed strength (the selection), `Some(false)` hover, `None` none.
    pub fn plate(&self, i: usize) -> Option<bool> {
        if self.selected == Some(i) {
            Some(true)
        } else {
            (self.hover == Some(i)).then_some(false)
        }
    }

    /// The close glyph is drawn on the selected and the hovered card.
    pub fn shows_close(&self, i: usize) -> bool {
        self.selected == Some(i) || self.hover == Some(i)
    }
}

/// What one paint draws: where the panel is in the window, the cards (`cards[i]` is card `i`), the selection and the colours.
#[derive(Clone, Copy)]
pub struct View<'a> {
    /// The panel's top-left corner in window pixels.
    pub origin: [f32; 2],
    pub cards: &'a [CardView<'a>],
    pub marks: Marks,
    pub pal: &'a Palette,
}

/// The icon of card `index` at `px` pixels (premultiplied RGBA), or `None` while it is not ready. The closure asks the
/// icon cache, which starts the request on the first miss.
pub type Icons<'a> = &'a mut dyn FnMut(usize, u32) -> Option<Arc<IconImage>>;

/// Paints the cards of a layout. Keep one per popup content.
#[derive(Debug)]
pub struct CardPainter {
    slots: Slots,
    /// How many cards were drawn last time (the slots after them are cleared when fewer are drawn).
    drawn: usize,
    /// The size the close glyph's image holds.
    close_px: Option<u32>,
}

impl CardPainter {
    pub fn new(slots: Slots) -> Self {
        Self {
            slots,
            drawn: 0,
            close_px: None,
        }
    }

    /// Draws the visible cards of `layout`.
    pub fn paint(
        &mut self,
        win: &mut GlassWindow,
        layout: &CardsLayout,
        view: &View<'_>,
        icons: Icons<'_>,
    ) {
        self.upload_close(win, layout.sizes.close_px);
        let title = TextStyle::regular(layout.sizes.title_px);
        let mut pen = Pen {
            win,
            origin: view.origin,
            pal: view.pal,
            slots: self.slots,
            text_h: measure("0", &title).1,
            title,
            layout,
        };
        let first = layout.first_index();
        for (k, rects) in layout.cards.iter().enumerate() {
            match view.cards.get(first + k) {
                Some(card) => pen.card(k, first + k, rects, (card, view.marks), &mut *icons),
                None => clear_card(pen.win, self.slots, k),
            }
        }
        for k in layout.cards.len()..self.drawn {
            clear_card(pen.win, self.slots, k);
        }
        self.drawn = layout.cards.len();
    }

    /// Clears everything the painter drew.
    pub fn clear(&mut self, win: &mut GlassWindow) {
        for k in 0..self.drawn {
            clear_card(win, self.slots, k);
        }
        self.drawn = 0;
    }

    /// Puts the close glyph into its image slot at `px`.
    fn upload_close(&mut self, win: &mut GlassWindow, px: u32) {
        if self.close_px == Some(px) {
            return;
        }
        let Some(img) = glyph::rasterize(Glyph::Close, px) else {
            return;
        };
        match win.set_image(
            self.slots.close_image(),
            &img.rgba,
            img.size[0],
            img.size[1],
            Alpha::Straight,
        ) {
            Ok(()) => self.close_px = Some(px),
            Err(e) => log::warn!("window cards: close glyph: {e}"),
        }
    }
}

/// One painting pass: the window and what every card needs.
struct Pen<'a, 'w> {
    win: &'w mut GlassWindow,
    origin: [f32; 2],
    pal: &'a Palette,
    slots: Slots,
    title: TextStyle,
    text_h: i32,
    layout: &'a CardsLayout,
}

impl<'a, 'w> Pen<'a, 'w> {
    fn card(
        &mut self,
        k: usize,
        i: usize,
        r: &CardRects,
        (card, marks): (&CardView<'_>, Marks),
        icons: Icons<'_>,
    ) {
        let plate = marks.plate(i);
        self.plate(k, r, plate);
        let ink = if plate.is_some() {
            self.pal.plate_text
        } else {
            self.pal.text
        };
        let sizes = self.layout.sizes;
        let icon = icons(i, sizes.icon_px);
        self.icon(k, Q_ICON, self.slots.icon_image(k), r.icon, icon);
        self.title(k, r.title, card.title, ink);
        if card.placeholder && sizes.big_icon_px > 0 {
            let side = sizes.big_icon_px as i32;
            let big = icons(i, sizes.big_icon_px);
            let at = centred(r.thumb_box, side);
            self.icon(k, Q_BIG, self.slots.big_image(k), at, big);
        } else {
            self.win.clear_quad(self.slots.quad(k, Q_BIG));
            self.win.clear_image(self.slots.big_image(k));
        }
        self.close(k, i, r.close, marks);
    }

    fn plate(&mut self, k: usize, r: &CardRects, plate: Option<bool>) {
        let slot = self.slots.quad(k, Q_PLATE);
        match plate {
            Some(pressed) => {
                let fill = self.pal.plate_of(pressed);
                let rect = r.card.shifted(self.origin);
                let radius = self.layout.sizes.card_radius as f32;
                self.win
                    .set_quad(slot, solid(Z_PLATE, rect, radius, fill, None));
            }
            None => {
                self.win.clear_quad(slot);
            }
        }
    }

    /// An app icon in `at` (a square), or a disc while the icon is not ready. `quad` and `image` are the slots.
    fn icon(
        &mut self,
        k: usize,
        quad: usize,
        image: usize,
        at: IRect,
        icon: Option<Arc<IconImage>>,
    ) {
        let slot = self.slots.quad(k, quad);
        let side = at.w as f32;
        let uploaded = icon.as_ref().is_some_and(|img| {
            self.win
                .set_image(image, &img.rgba, img.w, img.h, Alpha::Premultiplied)
                .map_err(|e| log::warn!("window cards: icon: {e}"))
                .is_ok()
        });
        if let (true, Some(img)) = (uploaded, &icon) {
            // The cache keeps the aspect: a little under the requested size is centred in the square.
            let (w, h) = ((img.w as f32).min(side), (img.h as f32).min(side));
            let rect = RectF {
                x: self.origin[0] + at.x as f32 + (side - w) / 2.0,
                y: self.origin[1] + at.y as f32 + (side - h) / 2.0,
                w,
                h,
            };
            self.win
                .set_quad(slot, solid(Z_ICON, rect, 0.0, [1.0; 4], Some(image)));
        } else {
            self.win.clear_image(image);
            let fill = style::faded(self.pal.text, 0.25);
            self.win.set_quad(
                slot,
                solid(Z_ICON, at.shifted(self.origin), side / 2.0, fill, None),
            );
        }
    }

    fn title(&mut self, k: usize, room: IRect, text: &str, ink: [f32; 4]) {
        let at = [
            self.origin[0] + room.x as f32,
            self.origin[1] + room.y as f32 + (room.h - self.text_h) as f32 / 2.0,
        ];
        put_text(
            self.win,
            self.slots.text + k,
            text,
            self.title.with_max_width(room.w.max(1) as u32),
            at,
            ink,
        );
    }

    /// The close glyph on the selected and the hovered card, with a plate under it while the pointer is on it.
    fn close(&mut self, k: usize, i: usize, close: IRect, marks: Marks) {
        let (plate, glyph) = (
            self.slots.quad(k, Q_CLOSE_PLATE),
            self.slots.quad(k, Q_CLOSE),
        );
        if !marks.shows_close(i) {
            self.win.clear_quad(plate);
            self.win.clear_quad(glyph);
            return;
        }
        let on = marks.hover == Some(i) && marks.hover_close;
        if on {
            let grow = (close.w / 4).max(2);
            let rect = IRect {
                x: close.x - grow,
                y: close.y - grow,
                w: close.w + 2 * grow,
                h: close.h + 2 * grow,
            };
            let fill = self.pal.plate_of(false);
            let radius = rect.w as f32 / 2.0;
            self.win.set_quad(
                plate,
                solid(Z_MARK, rect.shifted(self.origin), radius, fill, None),
            );
        } else {
            self.win.clear_quad(plate);
        }
        let ink = if on { self.pal.text } else { self.pal.dim };
        self.win.set_quad(
            glyph,
            solid(
                Z_ICON,
                close.shifted(self.origin),
                0.0,
                ink,
                Some(self.slots.close_image()),
            ),
        );
    }
}

/// Everything of card position `k`.
fn clear_card(win: &mut GlassWindow, slots: Slots, k: usize) {
    for q in [Q_PLATE, Q_ICON, Q_BIG, Q_CLOSE_PLATE, Q_CLOSE] {
        win.clear_quad(slots.quad(k, q));
    }
    win.clear_image(slots.icon_image(k));
    win.clear_image(slots.big_image(k));
    win.clear_text(slots.text + k);
}

/// A `side` square centred in `within`.
fn centred(within: IRect, side: i32) -> IRect {
    IRect {
        x: within.x + (within.w - side) / 2,
        y: within.y + (within.h - side) / 2,
        w: side,
        h: side,
    }
}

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

#[cfg(test)]
mod tests;
