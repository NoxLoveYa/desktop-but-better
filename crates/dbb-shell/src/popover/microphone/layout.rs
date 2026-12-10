//! The boxes of the microphone popover, what lies under a point and the controls Tab walks (`docs/audio-items.md` 5.4).
//! Pure: the shape of the popover goes in, rectangles come out. The master row and the list reuse the Sound popover's boxes.

use super::{px, style, IRect};
use crate::popover::pin_room;
use crate::popover::volume::devices::RowKind;
use crate::popover::volume::layout::{
    has_button, list_box, master, square, ListBox, Stack, Widths as MasterWidths, CHEVRON_BOX,
    CURRENT_H, GAP, HIDE_BTN, HIDE_INSET, INDENT, MUTE_BTN, MUTE_INSET, SLIDER_ROW_H, TRACK_MIN_W,
};

// Sizes at 100 % scale, in device pixels [U: taste]; the rest (glass, radius, rows, text) are the menus' and the Sound
// popover's.
pub const MIN_W: i32 = 300;
pub const MAX_W: i32 = 380;

/// What the user can point at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The master slider's band: the whole row between the mute button and the percent.
    Track,
    Mute,
    /// The current input's row (it opens and folds the list).
    Current,
    /// Row `i` of the list under the current one.
    List(usize),
    /// The hide (or show again) button of list row `i`.
    ListButton(usize),
    /// Row `i` of "In use".
    User(usize),
    /// The ignore (or restore) button of "In use" row `i`.
    UserButton(usize),
    /// "Sound settings…".
    Sound,
    /// "Microphone privacy…".
    Privacy,
}

/// The widths (device pixels) the layout needs from the text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Widths {
    /// "100%".
    pub percent: i32,
    /// The current input's name and adapter.
    pub current: i32,
    /// The widest row of the list.
    pub list: i32,
    /// The widest "In use" row (name and the "(ignored)" tag).
    pub users: i32,
    /// The widest link, the header and the empty line.
    pub action: i32,
}

/// What the popover holds, without sizes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shape {
    /// The current row opens a list: it shows a chevron and answers a click.
    pub expandable: bool,
    /// The rows under the current one.
    pub list: Vec<RowKind>,
    /// The apps listed under "In use" (none: the line that says so): `true` for a row whose ignore button works.
    pub users: Vec<bool>,
}

/// A row of "In use".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserBox {
    pub row: IRect,
    pub icon: IRect,
    /// Where the ignore (or restore) button is, and whether this row has one (an app with no image name has not).
    pub button: IRect,
    pub has_button: bool,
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
    pub header: IRect,
    /// The row of "No app is using the microphone".
    pub empty: Option<IRect>,
    pub users: Vec<UserBox>,
    pub sound: IRect,
    pub privacy: IRect,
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
    let users_min = rows + icon + icon_gap + widths.users + gap + px(HIDE_BTN + HIDE_INSET, dpi);
    let action_min = rows + widths.action;
    let wanted = px(MIN_W, dpi)
        .max(slider_min)
        .max(current_min)
        .max(list_min)
        .max(users_min)
        .max(action_min);
    wanted.min(px(MAX_W, dpi).max(slider_min))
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
        let master_widths = MasterWidths {
            percent: widths.percent,
            ..MasterWidths::default()
        };
        let (mute, band, track, percent, pin) = master(dpi, master_widths, top);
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
        let header = stack.next(px(style::HEADER_H, dpi));
        let (empty, users) = users_part(dpi, &shape.users, &mut stack);
        separators.push(stack.next(px(style::SEPARATOR_H, dpi)));
        let sound = stack.next(px(style::ROW_H, dpi));
        let privacy = stack.next(px(style::ROW_H, dpi));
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
            header,
            empty,
            users,
            sound,
            privacy,
        }
    }
}

/// The rows of "In use": one per app, or the line that says none.
fn users_part(dpi: u32, buttons: &[bool], stack: &mut Stack) -> (Option<IRect>, Vec<UserBox>) {
    if buttons.is_empty() {
        return (Some(stack.next(px(style::ROW_H, dpi))), Vec::new());
    }
    let (inset, side) = (px(style::ROW_PAD_X, dpi), px(style::ICON, dpi));
    let btn = px(HIDE_BTN, dpi);
    let rows = buttons
        .iter()
        .map(|&has_button| {
            let row = stack.next(px(style::ROW_H, dpi));
            UserBox {
                row,
                icon: square(row, side, row.x + inset),
                button: square(row, btn, row.x + row.w - px(HIDE_INSET, dpi) - btn),
                has_button,
            }
        })
        .collect();
    (None, rows)
}

/// A row of the list answers a click when it is not the dimmed note.
pub fn answers(kind: RowKind) -> bool {
    kind != RowKind::Note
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
        for (i, u) in self.users.iter().enumerate() {
            if u.has_button && u.button.contains(x, y) {
                return Some(Target::UserButton(i));
            }
            if u.row.contains(x, y) {
                return Some(Target::User(i));
            }
        }
        if self.sound.contains(x, y) {
            return Some(Target::Sound);
        }
        self.privacy.contains(x, y).then_some(Target::Privacy)
    }

    /// The box of a target (the plate under it); an empty box for one that is not there.
    pub fn rect(&self, t: Target) -> IRect {
        let list = |i: usize| self.list.get(i).map(|b| b.row);
        let user = |i: usize| self.users.get(i).map(|u| u.row);
        match t {
            Target::Track => Some(self.band),
            Target::Mute => Some(self.mute),
            Target::Current => Some(self.current),
            Target::List(i) | Target::ListButton(i) => list(i),
            Target::User(i) | Target::UserButton(i) => user(i),
            Target::Sound => Some(self.sound),
            Target::Privacy => Some(self.privacy),
        }
        .unwrap_or_default()
    }

    /// The controls Tab walks, in order: the slider, mute, the current input, the list, each app of "In use", the links.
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
        r.extend((0..self.users.len()).map(Target::User));
        r.push(Target::Sound);
        r.push(Target::Privacy);
        r
    }
}
