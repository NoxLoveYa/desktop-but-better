//! Layout of one menu level (docs/visual-design.md 3, W11): the size of the glass and where every row, glyph, label,
//! hint and chevron goes. Pure: text widths come from a `measure` function, so the tests need no fonts. Coordinates
//! are device pixels relative to the top-left of the glass.
//!
//! ```text
//!  PAD ┌─────────────────────────────────────────────┐
//!      │ ROW_PAD_X  lead  ICON_GAP  label …  hint  chevron │   one row: the hover plate is the whole row
//!      └─────────────────────────────────────────────┘
//! ```
//!
//! The leading column (glyph, or a check mark in its place) exists when any row of the level has one, so labels line
//! up. The chevron column exists when any row opens a submenu, so hints line up too.

use dbb_win::{glyph::Glyph, text::TextStyle};

use super::model::Row;
use super::style::{self, px};

/// Transparent pixels `dbb_win::text` puts around the ink of a text image.
pub const TEXT_PAD: i32 = 2;

/// What an image row shows until its icon is in the cache, when the row has no glyph of its own.
const PLACEHOLDER: Glyph = Glyph::File;

/// An integer rectangle: `x`, `y`, width, height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl IRect {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Item,
    Separator,
    Header,
}

/// What the leading column of an item shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lead {
    None,
    Check,
    Glyph(Glyph),
    /// The row's cache icon; the glyph is drawn until it arrives.
    Image(Glyph),
}

/// Where a line of text is drawn: the top-left of its image, and the width limit that makes it end in an ellipsis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextBox {
    pub origin: [f32; 2],
    pub max_width: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RowBox {
    /// Index in the model's rows.
    pub row: usize,
    pub kind: RowKind,
    /// The whole row; for an item this is the hover plate.
    pub rect: IRect,
    /// An enabled item: the pointer and the keyboard can rest on it.
    pub selectable: bool,
    pub lead: Lead,
    pub lead_rect: IRect,
    /// The label (items) or the text (headers).
    pub label: Option<TextBox>,
    pub hint: Option<TextBox>,
    /// The chevron of a row that opens a submenu.
    pub chevron: Option<IRect>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LevelLayout {
    /// Size of the glass.
    pub w: i32,
    pub h: i32,
    pub rows: Vec<RowBox>,
}

impl LevelLayout {
    /// The selectable row (index in the model) under a glass-relative point.
    pub fn row_at(&self, x: i32, y: i32) -> Option<usize> {
        self.rows
            .iter()
            .find(|r| r.selectable && r.rect.contains(x, y))
            .map(|r| r.row)
    }

    /// The box of model row `row`.
    pub fn row(&self, row: usize) -> Option<&RowBox> {
        self.rows.iter().find(|r| r.row == row)
    }
}

/// The padded size of the image `text` is drawn as, with its style.
pub type Measure<'a> = &'a dyn Fn(&str, &TextStyle) -> (i32, i32);

fn ink(w: i32) -> i32 {
    (w - 2 * TEXT_PAD).max(0)
}

/// The layout of `rows` at `dpi`.
pub fn layout(rows: &[Row], dpi: u32, measure: Measure<'_>) -> LevelLayout {
    let styles = style::styles(dpi);
    let pad = px(style::PAD, dpi);
    let row_pad = px(style::ROW_PAD_X, dpi);
    let icon = px(style::ICON, dpi);
    let chevron = px(style::CHEVRON, dpi);
    let hint_gap = px(style::HINT_GAP, dpi);

    let (lead_col, chevron_col) = columns(rows, dpi);

    // The width the content wants.
    let want = widest(rows, &styles, measure, hint_gap, lead_col, chevron_col);
    let w =
        (2 * pad + 2 * row_pad + want).clamp(px(style::MIN_WIDTH, dpi), px(style::MAX_WIDTH, dpi));
    let x0 = pad + row_pad; // content left
    let x1 = w - pad - row_pad; // content right
    let right = x1 - chevron_col; // where hints end
    let grid = Grid {
        dpi,
        pad,
        w,
        x0,
        x1,
        right,
        lead_col,
        icon,
        chevron,
        hint_gap,
    };

    let mut y = pad;
    let mut out = Vec::with_capacity(rows.len());
    for (i, r) in rows.iter().enumerate() {
        let b = row_box(&grid, &styles, measure, i, y, r);
        y += b.rect.h;
        out.push(b);
    }
    LevelLayout {
        w,
        h: y + pad,
        rows: out,
    }
}

/// The width of the leading column and of the chevron column (0 when no row has one).
fn columns(rows: &[Row], dpi: u32) -> (i32, i32) {
    let icon = px(style::ICON, dpi);
    let icon_gap = px(style::ICON_GAP, dpi);
    let chevron = px(style::CHEVRON, dpi);
    let chevron_gap = px(style::CHEVRON_GAP, dpi);

    let has_lead = rows.iter().any(|r| {
        matches!(
            r,
            Row::Item { glyph: Some(_), .. }
                | Row::Item { check: true, .. }
                | Row::Item { image: Some(_), .. }
        )
    });
    let has_chevron = rows.iter().any(|r| {
        matches!(
            r,
            Row::Item {
                submenu: Some(_),
                ..
            }
        )
    });
    let lead_col = if has_lead { icon + icon_gap } else { 0 };
    let chevron_col = if has_chevron {
        chevron_gap + chevron
    } else {
        0
    };
    (lead_col, chevron_col)
}

/// The widest content of any row, without the padding.
fn widest(
    rows: &[Row],
    styles: &style::Styles,
    measure: Measure<'_>,
    hint_gap: i32,
    lead_col: i32,
    chevron_col: i32,
) -> i32 {
    let mut want = 0;
    for r in rows {
        let content = match r {
            Row::Item {
                label, shortcut, ..
            } => {
                let l = ink(measure(label, &styles.label).0);
                let h = shortcut
                    .as_deref()
                    .map_or(0, |s| hint_gap + ink(measure(s, &styles.hint).0));
                lead_col + l + h + chevron_col
            }
            Row::Header(text) => ink(measure(text, &styles.header).0),
            Row::Separator => 0,
        };
        want = want.max(content);
    }
    want
}

/// The numbers every row of one level is placed with (device pixels).
struct Grid {
    dpi: u32,
    pad: i32,
    /// The width of the glass.
    w: i32,
    /// Content left and right, and where hints end.
    x0: i32,
    x1: i32,
    right: i32,
    lead_col: i32,
    icon: i32,
    chevron: i32,
    hint_gap: i32,
}

/// The box of row `i` (model row `r`), whose top is at `y`.
fn row_box(
    g: &Grid,
    styles: &style::Styles,
    measure: Measure<'_>,
    i: usize,
    y: i32,
    r: &Row,
) -> RowBox {
    match r {
        Row::Separator => separator_box(g, i, y),
        Row::Header(text) => header_box(g, styles, measure, i, y, text),
        Row::Item {
            label,
            glyph,
            shortcut,
            check,
            enabled,
            submenu,
            image,
            ..
        } => {
            let h = px(style::ROW_H, g.dpi);
            let lead = if *check {
                Lead::Check
            } else if image.is_some() {
                Lead::Image(glyph.unwrap_or(PLACEHOLDER))
            } else {
                glyph.map_or(Lead::None, Lead::Glyph)
            };
            let lead_rect = IRect {
                x: g.x0,
                y: y + (h - g.icon) / 2,
                w: g.icon,
                h: g.icon,
            };
            let label_x = g.x0 + g.lead_col;
            let hint = hint_of(g, styles, measure, y, h, shortcut.as_deref());
            let label_right = hint.as_ref().map_or(g.right, |(left, _)| left - g.hint_gap);
            let (_, lh) = measure(label, &styles.label);
            RowBox {
                row: i,
                kind: RowKind::Item,
                rect: IRect {
                    x: g.pad,
                    y,
                    w: g.w - 2 * g.pad,
                    h,
                },
                selectable: *enabled,
                lead,
                lead_rect,
                label: Some(TextBox {
                    origin: [(label_x - TEXT_PAD) as f32, (y + (h - lh) / 2) as f32],
                    max_width: (label_right - label_x + 2 * TEXT_PAD).max(1) as u32,
                }),
                hint: hint.map(|(_, b)| b),
                chevron: submenu.is_some().then_some(IRect {
                    x: g.x1 - g.chevron,
                    y: y + (h - g.chevron) / 2,
                    w: g.chevron,
                    h: g.chevron,
                }),
            }
        }
    }
}

/// The box of a separator row at `y`.
fn separator_box(g: &Grid, i: usize, y: i32) -> RowBox {
    let h = px(style::SEPARATOR_H, g.dpi);
    RowBox {
        row: i,
        kind: RowKind::Separator,
        rect: IRect {
            x: g.pad,
            y,
            w: g.w - 2 * g.pad,
            h,
        },
        selectable: false,
        lead: Lead::None,
        lead_rect: IRect::default(),
        label: None,
        hint: None,
        chevron: None,
    }
}

/// The box of a header row at `y`.
fn header_box(
    g: &Grid,
    styles: &style::Styles,
    measure: Measure<'_>,
    i: usize,
    y: i32,
    text: &str,
) -> RowBox {
    let h = px(style::HEADER_H, g.dpi);
    let (_, th) = measure(text, &styles.header);
    RowBox {
        row: i,
        kind: RowKind::Header,
        rect: IRect {
            x: g.pad,
            y,
            w: g.w - 2 * g.pad,
            h,
        },
        selectable: false,
        lead: Lead::None,
        lead_rect: IRect::default(),
        label: Some(TextBox {
            origin: [(g.x0 - TEXT_PAD) as f32, (y + (h - th) / 2) as f32],
            max_width: (g.x1 - g.x0 + 2 * TEXT_PAD).max(1) as u32,
        }),
        hint: None,
        chevron: None,
    }
}

/// The hint (shortcut) of an item row: its left edge and its text box.
fn hint_of(
    g: &Grid,
    styles: &style::Styles,
    measure: Measure<'_>,
    y: i32,
    h: i32,
    shortcut: Option<&str>,
) -> Option<(i32, TextBox)> {
    shortcut.map(|s| {
        let (iw, ih) = measure(s, &styles.hint);
        let left = g.right - ink(iw);
        (
            left,
            TextBox {
                origin: [(left - TEXT_PAD) as f32, (y + (h - ih) / 2) as f32],
                max_width: (iw).max(1) as u32,
            },
        )
    })
}

#[cfg(test)]
mod tests;
