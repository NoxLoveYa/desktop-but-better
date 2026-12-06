//! The media item of the right group: cover, title, artist and the three buttons, left of the tray row
//! (docs/media-player.md 5). What fits is `media_row::fit`; this places it.

use dbb_win::{glyph::Glyph, text::TextStyle};

use super::fit::Cursor;
use super::tray::{self, TrayItems};
use super::{cut, place, Area, Geo, Inputs, Item, Label, Measure, Placed, MIN_TITLE, TRAY_PX};
use crate::bar::Rect;
use crate::top_bar::media_row::{self, Buttons, MediaInputs, Plan, Sizes, Texts};
use crate::top_bar::style::TITLE_OPACITY;

/// The cover's box, a square (the picture, the app's icon or a note).
pub const COVER_PX: i32 = 20;
/// The cover's corner radius.
const COVER_RADIUS: i32 = 4;
/// Between the cover and the text.
const COVER_GAP: i32 = 6;
/// Between the title and the artist.
const TEXT_GAP: i32 = 8;
/// A button's glyph box; its plate is this plus the padding on both sides.
const GLYPH_PX: i32 = 14;
/// Between the item and the tray chevron (or the speaker).
const AFTER: i32 = 6;
/// The widest title with artist.
const TEXT_MAX: i32 = 200;

/// Where the item's parts are, window pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaBoxes {
    /// The cover's box; `None`: `top_bar.media_cover` is off.
    pub cover: Option<Rect>,
    /// The cover's corner radius.
    pub cover_radius: i32,
    /// The glyph boxes of the buttons: previous and next are gone on a narrow bar.
    pub prev: Option<Rect>,
    pub play: Rect,
    pub next: Option<Rect>,
    /// What the middle button shows.
    pub play_glyph: Glyph,
    /// Which buttons can be clicked: a disabled one is drawn dim and is under no pointer.
    pub on: [bool; 3],
    /// The whole item, previous to next: the glass plate behind it (`top_bar.item_background.media`) and the popover's
    /// anchor.
    pub island: Rect,
}

impl MediaBoxes {
    /// Whether the pointer may act on `item`: only the media buttons can be off.
    pub fn enabled(&self, item: Item) -> bool {
        match item {
            Item::MediaPrev => self.on[0],
            Item::MediaPlay => self.on[1],
            Item::MediaNext => self.on[2],
            _ => true,
        }
    }
}

/// What the item adds to the frame.
#[derive(Default)]
pub(super) struct MediaPlaced {
    pub(super) boxes: Option<MediaBoxes>,
    pub(super) title: Option<Label>,
    pub(super) artist: Option<Label>,
}

/// What [`plan`] decided: the fit and the measured texts it is made of.
struct Planned<'a> {
    input: &'a MediaInputs,
    fit: Plan,
    sizes: Sizes,
    title: Option<(Placed, TextStyle)>,
    artist: Option<(Placed, TextStyle)>,
    /// What the item takes of the group: its width and the gap after it.
    reserve: i32,
}

fn sizes(g: &Geo) -> Sizes {
    Sizes {
        pad: g.pad,
        cover: g.s(COVER_PX),
        cover_gap: g.s(COVER_GAP),
        text_gap: g.s(TEXT_GAP),
        button: g.s(GLYPH_PX) + 2 * g.pad,
        after: g.s(AFTER),
        text_max: g.s(TEXT_MAX),
        min_text: g.s(MIN_TITLE),
    }
}

/// `text` cut to `ink` pixels (whole when it is that narrow already), measured.
fn cut_to(
    measure: &dyn Measure,
    text: &str,
    style: TextStyle,
    whole: Placed,
    ink: Option<i32>,
) -> Option<(Placed, TextStyle)> {
    let ink = ink?;
    if ink >= whole.ink_w {
        return Some((whole, style));
    }
    let cut_style = cut(style, ink);
    place(measure, text, cut_style).map(|p| (p, cut_style))
}

/// What of the item fits in what the group has left, together with the tray chevron beside it. `None`: no item (it is off,
/// or there is no room); the tray row is then fitted into the whole room.
fn plan<'a>(
    i: &'a Inputs,
    measure: &dyn Measure,
    g: &Geo,
    style: TextStyle,
    cur: &Cursor,
) -> Option<Planned<'a>> {
    let input = i.media.as_ref()?;
    let s = sizes(g);
    let title = place(measure, &input.title, style);
    let artist = input
        .artist
        .as_deref()
        .and_then(|a| place(measure, a, style));
    let texts = Texts {
        title: title.as_ref().map_or(0, |p| p.ink_w),
        artist: artist.as_ref().map_or(0, |p| p.ink_w),
    };
    // The chevron is the one thing the tray row keeps: the item gets its level as long as it still fits beside it.
    let beside = i.tray.map_or(0, |_| g.s(TRAY_PX) + 2 * g.pad);
    let fit = media_row::fit(cur.room(), beside, &s, input.cover, texts)?;
    let (title, artist) = (
        title.and_then(|p| cut_to(measure, &input.title, style, p, fit.title)),
        artist
            .zip(input.artist.as_deref())
            .and_then(|(p, a)| cut_to(measure, a, style, p, fit.artist)),
    );
    Some(Planned {
        input,
        fit,
        sizes: s,
        title,
        artist,
        reserve: fit.reserve(&s),
    })
}

/// The media item and the tray row, the inner end of the right group. The item is the innermost, left of the row, and the
/// two are fitted together (`media_row::fit`): the item first, with the chevron beside it, then the row into what is left,
/// so the row yields (its icons into "more") before the item steps down. The row is placed first, from the edge inwards;
/// the item's room is held back from it and taken after.
pub(super) fn with_tray(
    i: &Inputs,
    measure: &dyn Measure,
    g: &Geo,
    style: TextStyle,
    cur: &mut Cursor,
    areas: &mut Vec<Area>,
) -> (TrayItems, MediaPlaced) {
    let planned = plan(i, measure, g, style, cur);
    let reserve = planned.as_ref().map_or(0, |p| p.reserve);
    cur.floor += reserve;
    let tray = tray::items(i, g, cur, areas);
    cur.floor -= reserve;
    let media = planned
        .and_then(|p| place_item(p, g, cur, areas))
        .unwrap_or_default();
    (tray, media)
}

/// Takes the item's place at the inner end of the group and lays its parts out. `None`: the cursor had no room (the plan
/// counted it, so this does not happen after a plan made from the same cursor).
fn place_item(
    p: Planned<'_>,
    g: &Geo,
    cur: &mut Cursor,
    areas: &mut Vec<Area>,
) -> Option<MediaPlaced> {
    let Planned {
        input,
        fit,
        sizes: s,
        title,
        artist,
        ..
    } = p;
    let left = cur.take(fit.reserve(&s))?;
    let info_w = fit.info_width(&s);
    let mut boxes_left = left + info_w;
    if info_w > 0 {
        areas.push(Area {
            item: Item::MediaInfo,
            rect: g.plate(left, boxes_left),
        });
    }
    let cover = fit.cover.then(|| g.glyph_box(left + s.pad, s.cover));
    let text_x = left + s.pad + if fit.cover { s.cover + s.cover_gap } else { 0 };
    let title_label = title
        .as_ref()
        .zip(fit.title)
        .map(|((p, st), _)| g.label_at(text_x, p, &input.title, *st, 1.0));
    let artist_label = artist
        .as_ref()
        .zip(input.artist.as_deref())
        .map(|((p, st), a)| {
            let x = text_x + fit.title.unwrap_or(0) + s.text_gap;
            g.label_at(x, p, a, *st, TITLE_OPACITY)
        });
    // The buttons, as many as fit; each is a plate of the same width and its glyph box inside.
    let mut button = |item: Item| {
        let plate = g.plate(boxes_left, boxes_left + s.button);
        boxes_left += s.button;
        areas.push(Area { item, rect: plate });
        g.glyph_box(plate.left + s.pad, g.s(GLYPH_PX))
    };
    let all = fit.buttons == Buttons::All;
    let prev = all.then(|| button(Item::MediaPrev));
    let play = button(Item::MediaPlay);
    let next = all.then(|| button(Item::MediaNext));
    let boxes = MediaBoxes {
        cover,
        cover_radius: g.s(COVER_RADIUS),
        prev,
        play,
        next,
        play_glyph: if input.playing {
            Glyph::MediaPause
        } else {
            Glyph::MediaPlay
        },
        on: [input.prev, input.play, input.next],
        island: g.plate(left, left + fit.width),
    };
    Some(MediaPlaced {
        boxes: Some(boxes),
        title: title_label,
        artist: artist_label,
    })
}
