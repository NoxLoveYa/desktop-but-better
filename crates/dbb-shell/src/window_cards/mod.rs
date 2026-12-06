//! Window cards: the layout, the painting and the live thumbnails that the dock's window list and the Alt+Tab switcher
//! share (docs/window-switching.md 4.1). Each caller keeps a `CardsLayout`, a `CardPainter` and a
//! `Thumbs` in its own `popup::Content`.
//!
//! ```text
//! layout.rs   layout(count, mode, limits, dpi) -> CardsLayout   sizes, rows and columns, scrolling, list mode (pure)
//! select.rs   Move, step, CardsLayout::{hit, move_selection, scroll}   selection and hit tests (pure)
//! paint.rs    CardPainter::paint                                plates, icons, titles, close glyphs, placeholders
//! thumbs.rs   Thumbs::sync                                      one DWM thumbnail per visible card, in a layer window
//! ```
//!
//! # Use
//!
//! 1. `layout(count, Mode::Row | Mode::Grid, Limits::row(work, dpi) | Limits::grid(work), dpi)` gives the panel size
//!    (`layout.panel`) and the card rectangles in panel pixels. `Content::plan` places the panel (`layout.sizes.panel_radius`
//!    is its corner radius, `layout.sizes.panel_pad` its padding); the glass origin in the window is the panel's.
//! 2. `Content::paint` calls `CardPainter::paint(window, &layout, &View { origin, cards, marks, pal }, icons)`: `cards[i]`
//!    is a [`CardView`] (title, whether the card has no live thumbnail: `Thumbs::placeholder(i)`), `marks` the selection and
//!    the hover, `icons` a closure over the icon cache (`dock::items::target_of` makes the `Target` of an `AppId`).
//! 3. Right after (and on every layout or scroll change) `Thumbs::sync(&layout, &sources, panel_at)` with `sources[i]` the
//!    window of card `i` and `panel_at` the panel's top-left on the screen. List mode registers none.
//! 4. `Content::opened` and `Content::raised` call `Thumbs::raise()`; `Content::closed` calls `Thumbs::release()` (also
//!    done by dropping).
//! 5. Events: `layout.hit(x, y)` (panel pixels) says which card and whether its close glyph; `layout.move_selection(sel,
//!    Move::from_vk(vk))` moves the selection and scrolls it into view; `layout.scroll(rows)` is the wheel. After a
//!    scroll or a selection move, paint and sync again.
//! 6. The window list changed: lay out again from the new count (keep the selection on the same window yourself), then
//!    `layout.set_first_row(old.first_row)` and `layout.show(selection)`.

mod layout;
mod paint;
mod select;
mod thumbs;

pub use layout::{
    fit_thumb, layout, CardRects, CardsLayout, Limits, Mode, Sizes, LIST_MAX_ROWS, MAX_VISIBLE,
};
pub use paint::{
    CardPainter, CardView, Icons, Marks, Slots, View, IMAGE_SLOTS, QUAD_SLOTS, TEXT_SLOTS,
};
pub use select::{scroll_into_view, scrolled, step, Hit, Move};
pub use thumbs::{ThumbSource, Thumbs};
