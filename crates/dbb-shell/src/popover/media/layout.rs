//! The boxes of the media popover (docs/media-player.md 6.1), in glass pixels. Every box is the 100 % rectangle of the
//! table scaled with `px`, so the sizes at 192 dpi are exactly double and the height does not depend on the track: the
//! three text rows and the seek row are always there; only the "Other players" block grows.

use super::super::{pin_box, IRect, PIN_GAP};
use crate::menu::style::{px, ROW_RADIUS};

/// The glass's width and the inset of its content, at 100 % scale.
pub const WIDTH: i32 = 300;
pub const INSET: i32 = 14;
/// The large cover's side (owner's decision) and its corner radius.
pub const COVER: i32 = 272;
pub const COVER_RADIUS: i32 = 10;
/// The knob of the seek bar, the track's height, and the dot under an active shuffle or repeat.
pub const KNOB: i32 = 12;
pub const TRACK_H: i32 = 4;
pub const DOT: i32 = 4;
/// The small cover (or app icon) of an "Other players" row and the row's play button.
pub const ROW_ART: i32 = 28;
pub const ROW_ART_RADIUS: i32 = 5;
/// Most "Other players" rows (the model gives at most this many).
pub const MAX_ROWS: usize = 4;

// Vertical positions at 100 % scale.
const HEADER_Y: i32 = 14;
const HEADER_H: i32 = 28;
const COVER_Y: i32 = 50;
const TITLE_Y: i32 = 334;
const ARTIST_Y: i32 = 356;
const ALBUM_Y: i32 = 374;
const BAND_Y: i32 = 398;
const BAND_H: i32 = 16;
const TIMES_Y: i32 = 414;
const TIMES_H: i32 = 14;
const TRANSPORT_Y: i32 = 434;
const TRANSPORT_H: i32 = 44;
const SEPARATOR_Y: i32 = 484;
const SEPARATOR_H: i32 = 11;
const HEADER_ROW_H: i32 = 26;
const ROW_H: i32 = 40;
/// The plates of the rows and of the open row: wider than the content, like the menus' rows.
const PLATE_X: i32 = 6;
const OPEN_H: i32 = 28;
const BOTTOM: i32 = 8;

/// What the user can point at or reach with Tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The seek band.
    Seek,
    Shuffle,
    Previous,
    Play,
    Next,
    Repeat,
    /// An "Other players" row (a click picks that player).
    Row(usize),
    /// The play/pause button of an "Other players" row.
    RowPlay(usize),
    /// The "Open <app>" row.
    Open,
}

/// Where everything is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    pub icon: IRect,
    /// The room of the app's name, up to the pin button.
    pub name: IRect,
    pub pin: IRect,
    pub cover: IRect,
    pub title: IRect,
    pub artist: IRect,
    pub album: IRect,
    /// The seek band (the hit area) and the track in it.
    pub band: IRect,
    pub track: IRect,
    pub elapsed: IRect,
    pub remaining: IRect,
    pub shuffle: IRect,
    pub previous: IRect,
    pub play: IRect,
    pub next: IRect,
    pub repeat: IRect,
    /// The separator above "Other players" (or the open row) and the one below the rows.
    pub separators: Vec<IRect>,
    /// `None` without other players.
    pub others_header: Option<IRect>,
    pub rows: Vec<IRect>,
    pub row_art: Vec<IRect>,
    pub row_play: Vec<IRect>,
    pub open: IRect,
}

impl Layout {
    /// The layout at `dpi` with `others` rows (at most [`MAX_ROWS`]).
    pub fn new(dpi: u32, others: usize) -> Self {
        let others = others.min(MAX_ROWS);
        let r = |x: i32, y: i32, w: i32, h: i32| IRect {
            x: px(x, dpi),
            y: px(y, dpi),
            w: px(w, dpi),
            h: px(h, dpi),
        };
        let inner = WIDTH - 2 * INSET;
        let header = r(INSET, HEADER_Y, inner, HEADER_H);
        let pin = pin_box(header, dpi);
        let name_x = px(38, dpi);
        let mut separators = vec![r(0, SEPARATOR_Y, WIDTH, SEPARATOR_H)];
        let mut y = SEPARATOR_Y + SEPARATOR_H;
        let (mut others_header, mut rows, mut row_art, mut row_play) =
            (None, Vec::new(), Vec::new(), Vec::new());
        if others > 0 {
            others_header = Some(r(INSET, y, inner, HEADER_ROW_H));
            y += HEADER_ROW_H;
            for _ in 0..others {
                rows.push(r(PLATE_X, y, WIDTH - 2 * PLATE_X, ROW_H));
                row_art.push(r(INSET, y + (ROW_H - ROW_ART) / 2, ROW_ART, ROW_ART));
                row_play.push(r(
                    WIDTH - INSET - ROW_ART,
                    y + (ROW_H - ROW_ART) / 2,
                    ROW_ART,
                    ROW_ART,
                ));
                y += ROW_H;
            }
            separators.push(r(0, y, WIDTH, SEPARATOR_H));
            y += SEPARATOR_H;
        }
        let open = r(PLATE_X, y, WIDTH - 2 * PLATE_X, OPEN_H);
        let centred = |cx: i32, side: i32| {
            r(
                cx - side / 2,
                TRANSPORT_Y + (TRANSPORT_H - side) / 2,
                side,
                side,
            )
        };
        Self {
            w: px(WIDTH, dpi),
            h: px(y + OPEN_H + BOTTOM, dpi),
            icon: r(INSET, HEADER_Y + (HEADER_H - 16) / 2, 16, 16),
            name: IRect {
                x: name_x,
                y: px(HEADER_Y, dpi),
                w: (pin.x - px(PIN_GAP, dpi) - name_x).max(1),
                h: px(HEADER_H, dpi),
            },
            pin,
            cover: r(INSET, COVER_Y, COVER, COVER),
            title: r(INSET, TITLE_Y, inner, 20),
            artist: r(INSET, ARTIST_Y, inner, 18),
            album: r(INSET, ALBUM_Y, inner, 16),
            band: r(INSET, BAND_Y, inner, BAND_H),
            track: r(INSET, BAND_Y + (BAND_H - TRACK_H) / 2, inner, TRACK_H),
            elapsed: r(INSET, TIMES_Y, inner / 2, TIMES_H),
            remaining: r(INSET + inner / 2, TIMES_Y, inner / 2, TIMES_H),
            shuffle: centred(INSET + 14, 28),
            previous: centred(90, 36),
            play: centred(150, 44),
            next: centred(210, 36),
            repeat: centred(WIDTH - INSET - 14, 28),
            separators,
            others_header,
            rows,
            row_art,
            row_play,
            open,
        }
    }

    /// The box of `target`; `None` for a row that does not exist.
    pub fn rect(&self, target: Target) -> Option<IRect> {
        Some(match target {
            Target::Seek => self.band,
            Target::Shuffle => self.shuffle,
            Target::Previous => self.previous,
            Target::Play => self.play,
            Target::Next => self.next,
            Target::Repeat => self.repeat,
            Target::Row(i) => *self.rows.get(i)?,
            Target::RowPlay(i) => *self.row_play.get(i)?,
            Target::Open => self.open,
        })
    }

    /// What lies under (`x`, `y`) (glass pixels): the geometry only; the popover leaves out what is absent or disabled.
    pub fn target_at(&self, x: i32, y: i32) -> Option<Target> {
        let fixed = [
            Target::Seek,
            Target::Shuffle,
            Target::Previous,
            Target::Play,
            Target::Next,
            Target::Repeat,
            Target::Open,
        ];
        let rows = (0..self.rows.len()).flat_map(|i| [Target::RowPlay(i), Target::Row(i)]);
        fixed
            .into_iter()
            .chain(rows)
            .find(|t| self.rect(*t).is_some_and(|r| r.contains(x, y)))
    }

    /// The plate's corner radius under `target`: a circle for the transport, the rows' radius for the rest.
    pub fn plate_radius(&self, target: Target, dpi: u32) -> f32 {
        match target {
            Target::Shuffle | Target::Previous | Target::Play | Target::Next | Target::Repeat => {
                self.rect(target).map_or(0, |r| r.w) as f32 / 2.0
            }
            _ => px(ROW_RADIUS, dpi) as f32,
        }
    }
}
