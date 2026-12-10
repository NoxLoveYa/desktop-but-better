//! The boxes of the Sound popover, what lies under a point and the controls Tab walks (docs/audio-items.md 3.3).
//! Pure: the shape of the popover goes in, rectangles come out.

use super::super::{pin_box, pin_room, IRect, PIN_GAP};
use super::devices::RowKind;
use super::{px, style};

// Sizes at 100 % scale, in device pixels [U: taste]; the glass, its radius, its film, the row height and the text
// sizes are the menus'.
pub const MIN_W: i32 = 320;
pub const MAX_W: i32 = 380;
pub const SLIDER_ROW_H: i32 = 44;
/// The mute button: a square plate with the speaker in it.
pub const MUTE_BTN: i32 = 30;
pub const MUTE_ICON: i32 = 20;
pub(in crate::popover) const MUTE_INSET: i32 = 4;
pub(in crate::popover) const GAP: i32 = 8;
/// The slider's least width when the other rows are narrow.
pub(in crate::popover) const TRACK_MIN_W: i32 = 130;
const TRACK_H: i32 = 4;
pub const THUMB: i32 = 16;
/// The current output's row, and how far the other outputs are indented under it.
pub const CURRENT_H: i32 = 32;
pub(in crate::popover) const INDENT: i32 = 12;
/// The hide button of a device row: its side and its distance from the row's right end.
pub(in crate::popover) const HIDE_BTN: i32 = 20;
pub(in crate::popover) const HIDE_INSET: i32 = 4;
/// The chevron's box (the glyph is `CHEVRON_ICON` in it).
pub(in crate::popover) const CHEVRON_BOX: i32 = 24;
pub const CHEVRON_ICON: i32 = 12;
/// An app row: its first line, the "on <device>" line, the icon's plate and icon, the name column, the least track.
pub const APP_H: i32 = 32;
pub const APP_TAG_H: i32 = 12;
const APP_TAG_AT: i32 = 30;
pub const APP_PLATE: i32 = 28;
pub const APP_ICON: i32 = 20;
const APP_NAME_W: i32 = 96;
const APP_TRACK_MIN_W: i32 = 100;
pub const APP_THUMB: i32 = 14;

/// What the user can point at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The master slider's band: the whole row between the mute button and the percent.
    Track,
    Mute,
    /// The current output's row (it opens and folds the list).
    Current,
    /// Row `i` of the list under the current one.
    List(usize),
    /// The hide (or show again) button of list row `i`.
    ListButton(usize),
    /// The icon of app row `i`: it mutes the app.
    AppMute(usize),
    /// The slider band of app row `i`.
    AppTrack(usize),
    Mixer,
    Settings,
}

/// The widths (device pixels) the layout needs from the text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Widths {
    /// "100%".
    pub percent: i32,
    /// The current output's name and adapter.
    pub current: i32,
    /// The widest row of the list.
    pub list: i32,
    /// The widest link and the header.
    pub action: i32,
}

/// What the popover holds, without sizes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shape {
    /// The current row opens a list: it shows a chevron and answers a click.
    pub expandable: bool,
    /// The rows under the current one.
    pub list: Vec<RowKind>,
    /// The Apps section: `None` when it is off; else one flag per row, `true` for a row with an "on <device>" line.
    pub apps: Option<Vec<bool>>,
    /// The "Volume mixer…" link.
    pub mixer: bool,
}

/// A row of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListBox {
    pub kind: RowKind,
    pub row: IRect,
    pub glyph: IRect,
    /// Where the hide (or show again) button is; only rows with a device have one.
    pub button: IRect,
}

/// An app row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppBox {
    pub row: IRect,
    /// The icon's plate: the mute target.
    pub plate: IRect,
    pub name: IRect,
    pub tag: Option<IRect>,
    /// The slider's hit area.
    pub band: IRect,
    pub track: IRect,
    pub percent: IRect,
}

/// Where everything is, in glass pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    pub mute: IRect,
    pub band: IRect,
    /// The track itself (a thin bar in the middle of the band); the thumb's centre travels from its left to its right
    /// edge.
    pub track: IRect,
    pub percent: IRect,
    /// The pin button, at the right end of the slider row, after the level.
    pub pin: IRect,
    pub separators: Vec<IRect>,
    pub current: IRect,
    pub current_glyph: IRect,
    pub chevron: IRect,
    pub expandable: bool,
    pub list: Vec<ListBox>,
    pub apps_header: Option<IRect>,
    /// The row of "No app is playing sound".
    pub apps_empty: Option<IRect>,
    pub apps: Vec<AppBox>,
    /// The header and the rows of the section (empty box: no section).
    pub apps_section: IRect,
    pub mixer: Option<IRect>,
    pub settings: IRect,
}

/// Rows stacked down the inside of the padding.
pub(in crate::popover) struct Stack {
    pub x: i32,
    pub w: i32,
    pub y: i32,
}

impl Stack {
    pub(in crate::popover) fn next(&mut self, h: i32) -> IRect {
        let r = IRect {
            x: self.x,
            y: self.y,
            w: self.w,
            h,
        };
        self.y += h;
        r
    }
}

/// The popover's width: the least that holds every row, between the minimum and the maximum.
fn width(dpi: u32, widths: Widths) -> i32 {
    let (pad, inset) = (px(style::PAD, dpi), px(style::ROW_PAD_X, dpi));
    let (btn, gap) = (px(MUTE_BTN, dpi), px(GAP, dpi));
    let (icon, icon_gap) = (px(style::ICON, dpi), px(style::ICON_GAP, dpi));
    let slider_min = pad
        + px(MUTE_INSET, dpi)
        + btn
        + gap
        + px(TRACK_MIN_W, dpi)
        + gap
        + widths.percent
        + pin_room(dpi)
        + pad;
    let rows = 2 * (pad + inset);
    let current_min = rows + icon + icon_gap + widths.current + gap + px(CHEVRON_BOX, dpi);
    let list_min = rows
        + px(INDENT, dpi)
        + icon
        + icon_gap
        + widths.list
        + gap
        + px(HIDE_BTN + HIDE_INSET, dpi);
    let action_min = rows + widths.action;
    let apps_min = pad + inset - px(APP_PLATE - APP_ICON, dpi) / 2
        + px(APP_PLATE, dpi)
        + 3 * gap
        + px(APP_NAME_W, dpi)
        + px(APP_TRACK_MIN_W, dpi)
        + widths.percent
        + inset
        + pad;
    let wanted = px(MIN_W, dpi)
        .max(slider_min)
        .max(current_min)
        .max(list_min)
        .max(action_min)
        .max(apps_min);
    wanted.min(px(MAX_W, dpi).max(slider_min).max(apps_min))
}

pub(in crate::popover) fn square(r: IRect, side: i32, x: i32) -> IRect {
    IRect {
        x,
        y: r.y + (r.h - side) / 2,
        w: side,
        h: side,
    }
}

impl Layout {
    pub fn new(dpi: u32, widths: Widths, shape: &Shape) -> Self {
        let pad = px(style::PAD, dpi);
        let w = width(dpi, widths);
        let slider_h = px(SLIDER_ROW_H, dpi);
        let top = IRect {
            x: pad,
            y: pad,
            w: w - 2 * pad,
            h: slider_h,
        };
        let mut stack = Stack {
            x: pad,
            w: w - 2 * pad,
            y: pad + slider_h,
        };
        let (mute, band, track, percent, pin) = master(dpi, widths, top);
        let mut separators = vec![stack.next(px(style::SEPARATOR_H, dpi))];
        let current = stack.next(px(CURRENT_H, dpi));
        let inset = px(style::ROW_PAD_X, dpi);
        let current_glyph = square(current, px(style::ICON, dpi), current.x + inset);
        let chevron_box = px(CHEVRON_BOX, dpi);
        let chevron = square(
            current,
            chevron_box,
            current.x + current.w - inset - chevron_box,
        );
        let list = shape
            .list
            .iter()
            .map(|k| list_box(dpi, *k, stack.next(px(style::ROW_H, dpi))))
            .collect();
        separators.push(stack.next(px(style::SEPARATOR_H, dpi)));
        let apps = apps_part(dpi, widths, shape, &mut stack);
        if shape.apps.is_some() {
            separators.push(stack.next(px(style::SEPARATOR_H, dpi)));
        }
        let mixer_at = shape.mixer.then(|| stack.next(px(style::ROW_H, dpi)));
        let settings = stack.next(px(style::ROW_H, dpi));
        Self {
            w,
            h: stack.y + pad,
            mute,
            band,
            track,
            percent,
            pin,
            separators,
            current,
            current_glyph,
            chevron,
            expandable: shape.expandable,
            list,
            apps_header: apps.header,
            apps_empty: apps.empty,
            apps: apps.rows,
            apps_section: apps.section,
            mixer: mixer_at,
            settings,
        }
    }
}

/// The master row: the mute button, the slider's band and track, the level's box and the pin.
pub(in crate::popover) fn master(
    dpi: u32,
    widths: Widths,
    row: IRect,
) -> (IRect, IRect, IRect, IRect, IRect) {
    let (btn, gap, thumb) = (px(MUTE_BTN, dpi), px(GAP, dpi), px(THUMB, dpi));
    let mute = IRect {
        x: row.x + px(MUTE_INSET, dpi),
        y: row.y + (row.h - btn) / 2,
        w: btn,
        h: btn,
    };
    let pin = pin_box(row, dpi);
    let percent = IRect {
        x: pin.x - px(PIN_GAP, dpi) - widths.percent,
        y: row.y,
        w: widths.percent,
        h: row.h,
    };
    let band = IRect {
        x: mute.x + mute.w + gap,
        y: row.y,
        w: (percent.x - gap - (mute.x + mute.w + gap)).max(1),
        h: row.h,
    };
    (mute, band, track_of(band, thumb, dpi), percent, pin)
}

pub(in crate::popover) fn track_of(band: IRect, thumb: i32, dpi: u32) -> IRect {
    let h = px(TRACK_H, dpi).max(1);
    IRect {
        x: band.x + thumb / 2,
        y: band.y + (band.h - h) / 2,
        w: (band.w - thumb).max(1),
        h,
    }
}

pub(in crate::popover) fn list_box(dpi: u32, kind: RowKind, row: IRect) -> ListBox {
    let inset = px(style::ROW_PAD_X, dpi);
    let side = px(style::ICON, dpi);
    let btn = px(HIDE_BTN, dpi);
    ListBox {
        kind,
        row,
        glyph: square(row, side, row.x + inset + px(INDENT, dpi)),
        button: square(row, btn, row.x + row.w - px(HIDE_INSET, dpi) - btn),
    }
}

/// The Apps section's boxes.
struct AppsPart {
    header: Option<IRect>,
    empty: Option<IRect>,
    rows: Vec<AppBox>,
    section: IRect,
}

fn apps_part(dpi: u32, widths: Widths, shape: &Shape, stack: &mut Stack) -> AppsPart {
    let Some(tags) = &shape.apps else {
        return AppsPart {
            header: None,
            empty: None,
            rows: Vec::new(),
            section: IRect::default(),
        };
    };
    let header = stack.next(px(style::HEADER_H, dpi));
    let (empty, rows) = if tags.is_empty() {
        (Some(stack.next(px(style::ROW_H, dpi))), Vec::new())
    } else {
        let rows = tags
            .iter()
            .map(|tag| {
                let h = px(APP_H, dpi) + if *tag { px(APP_TAG_H, dpi) } else { 0 };
                app_box(dpi, widths, stack.next(h), *tag)
            })
            .collect();
        (None, rows)
    };
    AppsPart {
        header: Some(header),
        empty,
        rows,
        section: IRect {
            x: stack.x,
            y: header.y,
            w: stack.w,
            h: stack.y - header.y,
        },
    }
}

fn app_box(dpi: u32, widths: Widths, row: IRect, tagged: bool) -> AppBox {
    let (inset, gap) = (px(style::ROW_PAD_X, dpi), px(GAP, dpi));
    let first = px(APP_H, dpi);
    let plate_side = px(APP_PLATE, dpi);
    let plate = IRect {
        x: row.x + inset - px(APP_PLATE - APP_ICON, dpi) / 2,
        y: row.y + (first - plate_side) / 2,
        w: plate_side,
        h: plate_side,
    };
    let name = IRect {
        x: plate.x + plate.w + gap,
        y: row.y,
        w: px(APP_NAME_W, dpi),
        h: first,
    };
    let percent = IRect {
        x: row.x + row.w - inset - widths.percent,
        y: row.y,
        w: widths.percent,
        h: first,
    };
    let left = name.x + name.w + gap;
    let band = IRect {
        x: left,
        y: row.y,
        w: (percent.x - gap - left).max(1),
        h: first,
    };
    let tag = tagged.then(|| IRect {
        x: name.x,
        y: row.y + px(APP_TAG_AT, dpi),
        w: (percent.x - gap - name.x).max(1),
        h: px(APP_TAG_H, dpi),
    });
    AppBox {
        row,
        plate,
        name,
        tag,
        band,
        track: track_of(band, px(APP_THUMB, dpi), dpi),
        percent,
    }
}

/// Where a turn of the wheel goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WheelTarget {
    Master,
    /// App row `i`.
    App(usize),
}

/// A row of the list answers a click when it is not the dimmed note.
pub fn answers(kind: RowKind) -> bool {
    kind != RowKind::Note
}

/// A row with an output has the hide (or show again) button.
pub fn has_button(kind: RowKind) -> bool {
    matches!(kind, RowKind::Device | RowKind::HiddenDevice)
}

impl Layout {
    /// The control at a point of the glass.
    pub fn target_at(&self, x: i32, y: i32) -> Option<Target> {
        if self.mute.contains(x, y) {
            return Some(Target::Mute);
        }
        if self.band.contains(x, y) {
            return Some(Target::Track);
        }
        if self.expandable && self.current.contains(x, y) {
            return Some(Target::Current);
        }
        for (i, b) in self.list.iter().enumerate() {
            if has_button(b.kind) && b.button.contains(x, y) {
                return Some(Target::ListButton(i));
            }
            if answers(b.kind) && b.row.contains(x, y) {
                return Some(Target::List(i));
            }
        }
        for (i, a) in self.apps.iter().enumerate() {
            if a.plate.contains(x, y) {
                return Some(Target::AppMute(i));
            }
            if a.band.contains(x, y) {
                return Some(Target::AppTrack(i));
            }
        }
        if self.mixer.is_some_and(|m| m.contains(x, y)) {
            return Some(Target::Mixer);
        }
        self.settings.contains(x, y).then_some(Target::Settings)
    }

    /// The box of a target (the plate under it); an empty box for one that is not there.
    pub fn rect(&self, t: Target) -> IRect {
        let list = |i: usize| self.list.get(i).map(|b| b.row);
        let app = |i: usize| self.apps.get(i);
        match t {
            Target::Track => Some(self.band),
            Target::Mute => Some(self.mute),
            Target::Current => Some(self.current),
            Target::List(i) | Target::ListButton(i) => list(i),
            Target::AppMute(i) => app(i).map(|a| a.plate),
            Target::AppTrack(i) => app(i).map(|a| a.band),
            Target::Mixer => self.mixer,
            Target::Settings => Some(self.settings),
        }
        .unwrap_or_default()
    }

    /// The controls Tab walks, in order: the master slider, mute, the current output, the list, each app's slider, the
    /// links.
    pub fn ring(&self) -> Vec<Target> {
        let mut r = vec![Target::Track, Target::Mute];
        if self.expandable {
            r.push(Target::Current);
        }
        r.extend(
            (0..self.list.len())
                .filter(|i| answers(self.list[*i].kind))
                .map(Target::List),
        );
        r.extend((0..self.apps.len()).map(Target::AppTrack));
        r.extend(self.mixer.map(|_| Target::Mixer));
        r.push(Target::Settings);
        r
    }

    /// Where a wheel at a point of the glass goes: over an app row, that app; elsewhere the master.
    pub fn wheel_target(&self, x: i32, y: i32) -> WheelTarget {
        self.apps
            .iter()
            .position(|a| a.row.contains(x, y))
            .map_or(WheelTarget::Master, WheelTarget::App)
    }
}
