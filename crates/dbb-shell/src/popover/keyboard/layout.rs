//! The boxes of the keyboard popover, who a press belongs to, and the order the focus walks the controls.

use dbb_win::keyboard::Entry;

use super::super::{pin_box, IRect};
use super::{px, style, CODE_W, WIDTH};

/// The most input methods listed; more adds a "More in Settings…" row.
pub const MAX_ROWS: usize = 12;

/// What the user can press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// An input method of the list, by index.
    Entry(usize),
    /// "More in Settings…": there are more input methods than rows.
    More,
    /// "Keyboard settings…".
    Settings,
}

/// The columns of an entry row, as offsets from the row's left edge (device pixels).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Columns {
    /// The check mark.
    pub check: i32,
    /// The code (its width is `code_w`).
    pub code: i32,
    pub code_w: i32,
    /// The language name; the layout name follows it.
    pub text: i32,
}

/// Where everything is, in glass pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    /// The first row: the title and the pin button.
    pub title: IRect,
    pub separators: [IRect; 2],
    /// One row per listed input method (at most [`MAX_ROWS`]).
    pub rows: Vec<IRect>,
    pub more: Option<IRect>,
    pub settings: IRect,
    pub pin: IRect,
    pub columns: Columns,
}

impl Layout {
    /// `code_w`: the width of the widest code in device pixels (the column is never narrower than [`CODE_W`]);
    /// `entries`: how many input methods the list has.
    pub fn new(dpi: u32, code_w: i32, entries: usize) -> Self {
        let (pad, inset) = (px(style::PAD, dpi), px(style::ROW_PAD_X, dpi));
        let w = px(WIDTH, dpi);
        let row_h = px(style::ROW_H, dpi);
        let mut y = pad;
        let mut next = |h: i32| {
            let r = IRect {
                x: pad,
                y,
                w: w - 2 * pad,
                h,
            };
            y += h;
            r
        };
        let title = next(row_h);
        let first = next(px(style::SEPARATOR_H, dpi));
        let rows: Vec<IRect> = (0..entries.min(MAX_ROWS)).map(|_| next(row_h)).collect();
        let more = (entries > MAX_ROWS).then(|| next(row_h));
        let second = next(px(style::SEPARATOR_H, dpi));
        let settings = next(row_h);
        let code_w = code_w.max(px(CODE_W, dpi));
        let code = inset + px(style::ICON, dpi) + px(style::ICON_GAP, dpi);
        Self {
            w,
            h: y + pad,
            title,
            separators: [first, second],
            rows,
            more,
            settings,
            pin: pin_box(title, dpi),
            columns: Columns {
                check: inset,
                code,
                code_w,
                text: code + code_w + px(style::ICON_GAP, dpi),
            },
        }
    }

    /// The control at a point of the glass.
    pub fn target_at(&self, x: i32, y: i32) -> Option<Target> {
        if self.settings.contains(x, y) {
            return Some(Target::Settings);
        }
        if self.more.is_some_and(|r| r.contains(x, y)) {
            return Some(Target::More);
        }
        self.rows
            .iter()
            .position(|r| r.contains(x, y))
            .map(Target::Entry)
    }

    /// The row of a control.
    pub fn rect(&self, t: Target) -> IRect {
        match t {
            Target::Entry(i) => self.rows[i],
            Target::More => self.more.unwrap_or(self.settings),
            Target::Settings => self.settings,
        }
    }
}

/// How the room right of the code column is shared between the language name and the layout name (device pixels):
/// both whole when they fit, else the language keeps at most three fifths and the layout name gets the rest.
/// Returns the language's room and the layout name's room after `gap`.
pub fn split(room: i32, lang_w: i32, name_w: i32, gap: i32) -> (i32, i32) {
    if lang_w + gap + name_w <= room {
        return (lang_w, name_w);
    }
    let lang = lang_w.min(room * 3 / 5);
    (lang, (room - lang - gap).max(0))
}

/// The same input method, whatever its code or name (a list that changed meanwhile can renumber the codes).
pub(super) fn same(a: &Entry, b: &Entry) -> bool {
    (a.kind, a.langid, a.hkl, a.clsid, a.profile) == (b.kind, b.langid, b.hkl, b.clsid, b.profile)
}

/// Where the input method `entry` is in `entries` now.
pub(super) fn find(entries: &[Entry], entry: &Entry) -> Option<usize> {
    entries.iter().position(|e| same(e, entry))
}

/// The controls in the order Tab and the arrows walk them: the listed input methods, "More in Settings…", the settings row.
pub(super) fn order(entries: usize) -> Vec<Target> {
    let mut all: Vec<Target> = (0..entries.min(MAX_ROWS)).map(Target::Entry).collect();
    if entries > MAX_ROWS {
        all.push(Target::More);
    }
    all.push(Target::Settings);
    all
}

/// Where the focus goes from `focus` by `step` (1 or -1) through `order`, round. Nothing focused: the first for a step
/// forward, the last for a step back.
pub(super) fn step_focus(order: &[Target], focus: Option<Target>, step: i32) -> Option<Target> {
    if order.is_empty() {
        return None;
    }
    let len = order.len() as i32;
    let at = focus
        .and_then(|f| order.iter().position(|t| *t == f))
        .map(|i| i as i32);
    let next = match at {
        Some(i) => (i + step).rem_euclid(len),
        None if step > 0 => 0,
        None => len - 1,
    };
    Some(order[next as usize])
}
