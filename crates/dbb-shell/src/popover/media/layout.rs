//! The boxes of the media popover (docs/media-player.md 6.1), in glass pixels. Every box is the 100 % rectangle of the
//! table scaled with `px`, so the sizes at 192 dpi are exactly double. What is absent leaves no gap: a text row with
//! nothing in it, the seek band and the times of a track without a timeline, the volume row of an app without a level.
//! Only the transport row, the title and the cover are always there.

use dbb_win::media::cover_height;

use super::super::{pin_box, IRect, PIN_GAP};
use super::model::Snap;
use crate::media::timeline::has_length;
use crate::menu::style::{px, ROW_RADIUS};

/// The glass's width and the inset of its content, at 100 % scale.
pub const WIDTH: i32 = 300;
pub const INSET: i32 = 14;
/// The large cover's width (owner's decision; its height follows the picture's shape) and its corner radius.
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
/// The volume row: the mute plate, the thumb of the slider (the volume popover's), the room of the level text.
pub const MUTE_BTN: i32 = 28;
pub const THUMB: i32 = 16;
pub const LEVEL_W: i32 = 72;

// Vertical positions and gaps at 100 % scale.
const HEADER_Y: i32 = 14;
const HEADER_H: i32 = 28;
const COVER_Y: i32 = 50;
const TITLE_GAP: i32 = 10;
const TITLE_H: i32 = 20;
const TITLE_PITCH: i32 = 22;
const ARTIST_H: i32 = 18;
const ALBUM_H: i32 = 16;
const TEXT_TO_BAND: i32 = 4;
const BAND_H: i32 = 16;
const TIMES_H: i32 = 14;
const TIMES_TO_TRANSPORT: i32 = 6;
const TEXT_TO_TRANSPORT: i32 = 8;
const TRANSPORT_H: i32 = 40;
const VOLUME_GAP: i32 = 4;
const VOLUME_H: i32 = 32;
const SEPARATOR_GAP: i32 = 4;
const SEPARATOR_H: i32 = 11;
const HEADER_ROW_H: i32 = 26;
const ROW_H: i32 = 40;
/// The plates of the rows and of the open row: wider than the content, like the menus' rows.
const PLATE_X: i32 = 6;
const OPEN_H: i32 = 28;
const BOTTOM: i32 = 8;

/// What the shape of the popover depends on: when it changes the popover is laid out again (and resized).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    /// "Other players" rows (at most [`MAX_ROWS`]).
    pub rows: usize,
    /// The cover box's height at 100 % scale: the picture's shape, between 16:9 wide and 9:16 tall; a square without
    /// a cover.
    pub cover_h: i32,
    pub artist: bool,
    pub album: bool,
    /// The seek band and the times: the session has a timeline with a length.
    pub seek: bool,
    /// The volume row: there is a level to show.
    pub volume: bool,
}

impl Default for Shape {
    /// Everything there, no other players, a square cover.
    fn default() -> Self {
        Self {
            rows: 0,
            cover_h: COVER,
            artist: true,
            album: true,
            seek: true,
            volume: true,
        }
    }
}

impl Shape {
    /// The shape of what `snap` shows (`None`: the default).
    pub fn of(snap: Option<&Snap>) -> Self {
        let Some(snap) = snap else {
            return Self::default();
        };
        let s = snap.session();
        let cover_h = match s.cover.as_ref().map(|c| c.source) {
            Some((w, h)) if w > 0 && h > 0 => cover_height(COVER as u32, w, h) as i32,
            _ => COVER,
        };
        Self {
            rows: snap.others.len().min(MAX_ROWS),
            cover_h,
            artist: !s.artist.is_empty(),
            album: !s.album.is_empty(),
            seek: s.timeline.as_ref().is_some_and(has_length),
            volume: snap.volume.is_some(),
        }
    }
}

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
    /// The speaker: mutes and unmutes the app (or the system).
    Mute,
    /// The volume slider.
    Volume,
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
    pub shape: Shape,
    pub w: i32,
    pub h: i32,
    pub icon: IRect,
    /// The room of the app's name, up to the pin button.
    pub name: IRect,
    pub pin: IRect,
    pub cover: IRect,
    pub title: IRect,
    /// Zero high when the row is absent.
    pub artist: IRect,
    pub album: IRect,
    /// The seek band (the hit area) and the track in it; zero high without a timeline.
    pub band: IRect,
    pub track: IRect,
    pub elapsed: IRect,
    pub remaining: IRect,
    pub shuffle: IRect,
    pub previous: IRect,
    pub play: IRect,
    pub next: IRect,
    pub repeat: IRect,
    /// The speaker plate, the slider's hit band and the track in it, and the room of the level text; zero high without
    /// a volume row.
    pub mute: IRect,
    pub slider: IRect,
    pub vtrack: IRect,
    pub level: IRect,
    /// The separator above "Other players" (or the open row) and the one below the rows.
    pub separators: Vec<IRect>,
    /// `None` without other players.
    pub others_header: Option<IRect>,
    pub rows: Vec<IRect>,
    pub row_art: Vec<IRect>,
    pub row_play: Vec<IRect>,
    pub open: IRect,
}

/// Rectangles in glass pixels from the 100 % table at `dpi`.
#[derive(Clone, Copy)]
struct Ruler {
    dpi: u32,
}

impl Ruler {
    fn r(self, x: i32, y: i32, w: i32, h: i32) -> IRect {
        IRect {
            x: px(x, self.dpi),
            y: px(y, self.dpi),
            w: px(w, self.dpi),
            h: px(h, self.dpi),
        }
    }
}

const INNER: i32 = WIDTH - 2 * INSET;

/// The title and the artist and album rows that are there (the others have no height); `end` is where the block ends.
struct Texts {
    title: IRect,
    artist: IRect,
    album: IRect,
    end: i32,
}

fn texts(r: Ruler, shape: &Shape) -> Texts {
    let mut y = COVER_Y + shape.cover_h.max(1) + TITLE_GAP;
    let title = r.r(INSET, y, INNER, TITLE_H);
    y += TITLE_PITCH;
    let mut row = |there: bool, h: i32| {
        let h = if there { h } else { 0 };
        let rect = r.r(INSET, y, INNER, h);
        y += h;
        rect
    };
    let artist = row(shape.artist, ARTIST_H);
    let album = row(shape.album, ALBUM_H);
    Texts {
        title,
        artist,
        album,
        end: y,
    }
}

/// The seek band and the times below `y`, or nothing (no height); `end` is the top of the transport row.
struct Seek {
    band: IRect,
    track: IRect,
    elapsed: IRect,
    remaining: IRect,
    end: i32,
}

fn seek(r: Ruler, shape: &Shape, y: i32) -> Seek {
    if !shape.seek {
        let none = r.r(INSET, y, INNER, 0);
        return Seek {
            band: none,
            track: none,
            elapsed: none,
            remaining: none,
            end: y + TEXT_TO_TRANSPORT,
        };
    }
    let band_y = y + TEXT_TO_BAND;
    let times_y = band_y + BAND_H;
    Seek {
        band: r.r(INSET, band_y, INNER, BAND_H),
        track: r.r(INSET, band_y + (BAND_H - TRACK_H) / 2, INNER, TRACK_H),
        elapsed: r.r(INSET, times_y, INNER / 2, TIMES_H),
        remaining: r.r(INSET + INNER / 2, times_y, INNER / 2, TIMES_H),
        end: times_y + TIMES_H + TIMES_TO_TRANSPORT,
    }
}

/// The volume row below `y`, or nothing (no height): the speaker, the slider (its thumb stays inside its band), the level.
struct VolumeRow {
    mute: IRect,
    slider: IRect,
    track: IRect,
    level: IRect,
    end: i32,
}

fn volume_row(r: Ruler, shape: &Shape, y: i32) -> VolumeRow {
    if !shape.volume {
        let none = r.r(INSET, y, 0, 0);
        return VolumeRow {
            mute: none,
            slider: none,
            track: none,
            level: none,
            end: y,
        };
    }
    let row_y = y + VOLUME_GAP;
    let x = INSET + MUTE_BTN + 6;
    let w = INNER - MUTE_BTN - 6 - LEVEL_W - 4;
    VolumeRow {
        mute: r.r(INSET, row_y + (VOLUME_H - MUTE_BTN) / 2, MUTE_BTN, MUTE_BTN),
        slider: r.r(x, row_y, w, VOLUME_H),
        track: r.r(
            x + THUMB / 2,
            row_y + (VOLUME_H - TRACK_H) / 2,
            w - THUMB,
            TRACK_H,
        ),
        level: r.r(INSET + INNER - LEVEL_W, row_y, LEVEL_W, VOLUME_H),
        end: row_y + VOLUME_H,
    }
}

/// The separators, the "Other players" and the open row below `y`; `end` is the bottom of the open row.
struct Bottom {
    separators: Vec<IRect>,
    header: Option<IRect>,
    rows: Vec<IRect>,
    art: Vec<IRect>,
    play: Vec<IRect>,
    open: IRect,
    end: i32,
}

fn bottom(r: Ruler, others: usize, mut y: i32) -> Bottom {
    y += SEPARATOR_GAP;
    let mut separators = vec![r.r(0, y, WIDTH, SEPARATOR_H)];
    y += SEPARATOR_H;
    let mut out = Bottom {
        separators: Vec::new(),
        header: None,
        rows: Vec::new(),
        art: Vec::new(),
        play: Vec::new(),
        open: IRect::default(),
        end: 0,
    };
    if others > 0 {
        out.header = Some(r.r(INSET, y, INNER, HEADER_ROW_H));
        y += HEADER_ROW_H;
        for _ in 0..others {
            let mid = y + (ROW_H - ROW_ART) / 2;
            out.rows.push(r.r(PLATE_X, y, WIDTH - 2 * PLATE_X, ROW_H));
            out.art.push(r.r(INSET, mid, ROW_ART, ROW_ART));
            out.play
                .push(r.r(WIDTH - INSET - ROW_ART, mid, ROW_ART, ROW_ART));
            y += ROW_H;
        }
        separators.push(r.r(0, y, WIDTH, SEPARATOR_H));
        y += SEPARATOR_H;
    }
    out.separators = separators;
    out.open = r.r(PLATE_X, y, WIDTH - 2 * PLATE_X, OPEN_H);
    out.end = y + OPEN_H;
    out
}

impl Layout {
    /// The layout at `dpi` for `shape`, top to bottom: header, cover, texts, seek, transport, volume, the rest.
    pub fn new(dpi: u32, shape: Shape) -> Self {
        let r = Ruler { dpi };
        let pin = pin_box(r.r(INSET, HEADER_Y, INNER, HEADER_H), dpi);
        let name_x = px(38, dpi);
        let text = texts(r, &shape);
        let seek = seek(r, &shape, text.end);
        let transport_y = seek.end;
        let centred = |cx: i32, side: i32| {
            r.r(
                cx - side / 2,
                transport_y + (TRANSPORT_H - side) / 2,
                side,
                side,
            )
        };
        let volume = volume_row(r, &shape, transport_y + TRANSPORT_H);
        let rest = bottom(r, shape.rows.min(MAX_ROWS), volume.end);
        Self {
            shape,
            w: px(WIDTH, dpi),
            h: px(rest.end + BOTTOM, dpi),
            icon: r.r(INSET, HEADER_Y + (HEADER_H - 16) / 2, 16, 16),
            name: IRect {
                x: name_x,
                y: px(HEADER_Y, dpi),
                w: (pin.x - px(PIN_GAP, dpi) - name_x).max(1),
                h: px(HEADER_H, dpi),
            },
            pin,
            cover: r.r(INSET, COVER_Y, COVER, shape.cover_h.max(1)),
            title: text.title,
            artist: text.artist,
            album: text.album,
            band: seek.band,
            track: seek.track,
            elapsed: seek.elapsed,
            remaining: seek.remaining,
            shuffle: centred(INSET + 14, 28),
            previous: centred(90, 32),
            play: centred(150, TRANSPORT_H),
            next: centred(210, 32),
            repeat: centred(WIDTH - INSET - 14, 28),
            mute: volume.mute,
            slider: volume.slider,
            vtrack: volume.track,
            level: volume.level,
            separators: rest.separators,
            others_header: rest.header,
            rows: rest.rows,
            row_art: rest.art,
            row_play: rest.play,
            open: rest.open,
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
            Target::Mute => self.mute,
            Target::Volume => self.slider,
            Target::Row(i) => *self.rows.get(i)?,
            Target::RowPlay(i) => *self.row_play.get(i)?,
            Target::Open => self.open,
        })
    }

    /// What lies under (`x`, `y`) (glass pixels): the geometry only; the popover leaves out what is absent or disabled.
    /// An absent band or volume row has no height and is never hit.
    pub fn target_at(&self, x: i32, y: i32) -> Option<Target> {
        let fixed = [
            Target::Seek,
            Target::Shuffle,
            Target::Previous,
            Target::Play,
            Target::Next,
            Target::Repeat,
            Target::Mute,
            Target::Volume,
            Target::Open,
        ];
        let rows = (0..self.rows.len()).flat_map(|i| [Target::RowPlay(i), Target::Row(i)]);
        fixed
            .into_iter()
            .chain(rows)
            .find(|t| self.rect(*t).is_some_and(|r| r.contains(x, y)))
    }

    /// The plate's corner radius under `target`: a circle for the transport and the speaker, the rows' radius for the rest.
    pub fn plate_radius(&self, target: Target, dpi: u32) -> f32 {
        match target {
            Target::Shuffle
            | Target::Previous
            | Target::Play
            | Target::Next
            | Target::Repeat
            | Target::Mute => self.rect(target).map_or(0, |r| r.w) as f32 / 2.0,
            _ => px(ROW_RADIUS, dpi) as f32,
        }
    }
}
