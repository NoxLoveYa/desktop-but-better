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
    let icon_gap = px(style::ICON_GAP, dpi);
    let chevron = px(style::CHEVRON, dpi);
    let chevron_gap = px(style::CHEVRON_GAP, dpi);
    let hint_gap = px(style::HINT_GAP, dpi);

    let has_lead = rows.iter().any(|r| {
        matches!(
            r,
            Row::Item { glyph: Some(_), .. } | Row::Item { check: true, .. }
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

    // The width the content wants.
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
    let w =
        (2 * pad + 2 * row_pad + want).clamp(px(style::MIN_WIDTH, dpi), px(style::MAX_WIDTH, dpi));
    let x0 = pad + row_pad; // content left
    let x1 = w - pad - row_pad; // content right
    let right = x1 - chevron_col; // where hints end

    let mut y = pad;
    let mut out = Vec::with_capacity(rows.len());
    for (i, r) in rows.iter().enumerate() {
        match r {
            Row::Separator => {
                let h = px(style::SEPARATOR_H, dpi);
                out.push(RowBox {
                    row: i,
                    kind: RowKind::Separator,
                    rect: IRect {
                        x: pad,
                        y,
                        w: w - 2 * pad,
                        h,
                    },
                    selectable: false,
                    lead: Lead::None,
                    lead_rect: IRect::default(),
                    label: None,
                    hint: None,
                    chevron: None,
                });
                y += h;
            }
            Row::Header(text) => {
                let h = px(style::HEADER_H, dpi);
                let (_, th) = measure(text, &styles.header);
                out.push(RowBox {
                    row: i,
                    kind: RowKind::Header,
                    rect: IRect {
                        x: pad,
                        y,
                        w: w - 2 * pad,
                        h,
                    },
                    selectable: false,
                    lead: Lead::None,
                    lead_rect: IRect::default(),
                    label: Some(TextBox {
                        origin: [(x0 - TEXT_PAD) as f32, (y + (h - th) / 2) as f32],
                        max_width: (x1 - x0 + 2 * TEXT_PAD).max(1) as u32,
                    }),
                    hint: None,
                    chevron: None,
                });
                y += h;
            }
            Row::Item {
                label,
                glyph,
                shortcut,
                check,
                enabled,
                submenu,
                ..
            } => {
                let h = px(style::ROW_H, dpi);
                let lead = if *check {
                    Lead::Check
                } else {
                    glyph.map_or(Lead::None, Lead::Glyph)
                };
                let lead_rect = IRect {
                    x: x0,
                    y: y + (h - icon) / 2,
                    w: icon,
                    h: icon,
                };
                let label_x = x0 + lead_col;
                let hint = shortcut.as_deref().map(|s| {
                    let (iw, ih) = measure(s, &styles.hint);
                    let left = right - ink(iw);
                    (
                        left,
                        TextBox {
                            origin: [(left - TEXT_PAD) as f32, (y + (h - ih) / 2) as f32],
                            max_width: (iw).max(1) as u32,
                        },
                    )
                });
                let label_right = hint.as_ref().map_or(right, |(left, _)| left - hint_gap);
                let (_, lh) = measure(label, &styles.label);
                out.push(RowBox {
                    row: i,
                    kind: RowKind::Item,
                    rect: IRect {
                        x: pad,
                        y,
                        w: w - 2 * pad,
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
                        x: x1 - chevron,
                        y: y + (h - chevron) / 2,
                        w: chevron,
                        h: chevron,
                    }),
                });
                y += h;
            }
        }
    }
    LevelLayout {
        w,
        h: y + pad,
        rows: out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menu::model::MenuModel;

    /// 7 px per character, 18 px high, plus the padding.
    fn fake(text: &str, style: &TextStyle) -> (i32, i32) {
        let per = style.px as i32 * 7 / 13;
        (
            text.chars().count() as i32 * per + 2 * TEXT_PAD,
            style.px as i32 + 5,
        )
    }

    fn lay(rows: &[Row]) -> LevelLayout {
        layout(rows, 96, &fake)
    }

    fn app_menu() -> Vec<Row> {
        vec![
            Row::header("Finder"),
            Row::item(1, "New window")
                .with_glyph(Glyph::Plus)
                .with_shortcut("Ctrl+N"),
            Row::item(2, "Minimise")
                .with_glyph(Glyph::Minimise)
                .with_shortcut("Win+Down"),
            Row::item(3, "Hide others"),
            Row::Separator,
            Row::item(4, "Close window").with_shortcut("Alt+F4"),
            Row::item(5, "Quit app").with_glyph(Glyph::Quit).disabled(),
        ]
    }

    #[test]
    fn rows_stack_top_to_bottom_inside_the_padding() {
        let l = lay(&app_menu());
        assert_eq!(l.rows.len(), 7);
        let mut y = style::PAD;
        for r in &l.rows {
            assert_eq!(r.rect.y, y);
            assert_eq!((r.rect.x, r.rect.w), (style::PAD, l.w - 2 * style::PAD));
            y += r.rect.h;
        }
        assert_eq!(l.h, y + style::PAD);
        let heights: Vec<i32> = l.rows.iter().map(|r| r.rect.h).collect();
        assert_eq!(heights, vec![26, 28, 28, 28, 11, 28, 28]);
    }

    #[test]
    fn only_enabled_items_are_selectable() {
        let l = lay(&app_menu());
        let sel: Vec<bool> = l.rows.iter().map(|r| r.selectable).collect();
        assert_eq!(sel, vec![false, true, true, true, false, true, false]);
        assert_eq!(l.row_at(60, l.rows[1].rect.y + 3), Some(1));
        assert_eq!(l.row_at(60, l.rows[0].rect.y + 3), None, "the header");
        assert_eq!(l.row_at(60, l.rows[4].rect.y + 3), None, "the separator");
        assert_eq!(l.row_at(60, l.rows[6].rect.y + 3), None, "the disabled row");
        assert_eq!(
            l.row_at(1, l.rows[1].rect.y + 3),
            None,
            "the padding left of the plate"
        );
        assert_eq!(l.row_at(60, 2), None, "the padding above");
    }

    #[test]
    fn labels_line_up_when_any_row_has_a_leading_icon() {
        let l = lay(&app_menu());
        let xs: Vec<f32> = l
            .rows
            .iter()
            .filter(|r| r.kind == RowKind::Item)
            .map(|r| r.label.unwrap().origin[0])
            .collect();
        assert!(xs.windows(2).all(|w| w[0] == w[1]), "{xs:?}");
        // Past the content edge, the icon column and its gap.
        let lead = style::PAD + style::ROW_PAD_X;
        assert_eq!(
            xs[0],
            (lead + style::ICON + style::ICON_GAP - TEXT_PAD) as f32
        );
        assert_eq!(l.rows[1].lead, Lead::Glyph(Glyph::Plus));
        assert_eq!(l.rows[1].lead_rect.x, lead);
        assert_eq!(
            l.rows[3].lead,
            Lead::None,
            "no glyph on this row, the column stays"
        );
    }

    #[test]
    fn a_menu_with_no_icons_has_no_leading_column() {
        let l = lay(&[Row::item(1, "Alpha"), Row::item(2, "Beta")]);
        assert_eq!(
            l.rows[0].label.unwrap().origin[0],
            (style::PAD + style::ROW_PAD_X - TEXT_PAD) as f32
        );
    }

    #[test]
    fn a_check_mark_takes_the_place_of_the_glyph_and_makes_the_column() {
        let l = lay(&[
            Row::item(1, "Chrome — Inbox").checked(true),
            Row::item(2, "Chrome — Docs"),
            Row::item(3, "Folder")
                .with_glyph(Glyph::Folder)
                .checked(true),
        ]);
        assert_eq!(l.rows[0].lead, Lead::Check);
        assert_eq!(l.rows[1].lead, Lead::None);
        assert_eq!(
            l.rows[2].lead,
            Lead::Check,
            "a checked row shows the check, not its glyph"
        );
        assert_eq!(
            l.rows[0].label.unwrap().origin[0],
            l.rows[1].label.unwrap().origin[0]
        );
        assert!(
            l.rows[1].label.unwrap().origin[0]
                > (style::PAD + style::ROW_PAD_X + style::ICON) as f32
        );
    }

    #[test]
    fn hints_are_right_aligned_and_never_touch_the_label() {
        let l = lay(&app_menu());
        let ends: Vec<f32> = l
            .rows
            .iter()
            .filter_map(|r| {
                r.hint
                    .map(|h| h.origin[0] + h.max_width as f32 - TEXT_PAD as f32)
            })
            .collect();
        assert_eq!(ends.len(), 3);
        assert!(ends.windows(2).all(|w| w[0] == w[1]), "{ends:?}");
        let right = (l.w - style::PAD - style::ROW_PAD_X) as f32;
        assert_eq!(ends[0], right, "the hint ends at the content edge");
        for r in &l.rows {
            if let (Some(lab), Some(h)) = (r.label, r.hint) {
                let label_end = lab.origin[0] + lab.max_width as f32 - TEXT_PAD as f32;
                let hint_start = h.origin[0] + TEXT_PAD as f32;
                assert!(
                    hint_start - label_end >= style::HINT_GAP as f32 - 0.5,
                    "{label_end} {hint_start}"
                );
            }
        }
    }

    #[test]
    fn the_chevron_column_keeps_hints_clear_of_the_chevrons() {
        let rows = vec![
            Row::item(1, "New window").with_shortcut("Ctrl+N"),
            Row::submenu("Appearance", vec![Row::item(2, "Auto")]),
        ];
        let l = lay(&rows);
        assert!(l.rows[0].chevron.is_none());
        let chev = l.rows[1].chevron.expect("a chevron");
        assert_eq!(
            chev.x + chev.w,
            l.w - style::PAD - style::ROW_PAD_X,
            "the chevron ends at the content edge"
        );
        let h = l.rows[0].hint.unwrap();
        let hint_end = h.origin[0] + h.max_width as f32 - TEXT_PAD as f32;
        assert!(
            hint_end <= chev.x as f32 - style::CHEVRON_GAP as f32 + 0.5,
            "{hint_end} vs {chev:?}"
        );
    }

    #[test]
    fn the_width_follows_the_content_within_its_limits() {
        let short = lay(&[Row::item(1, "A")]);
        assert_eq!(short.w, style::MIN_WIDTH);
        let wide = lay(&[Row::item(1, "A rather long label for a menu row")
            .with_shortcut("Ctrl+Shift+Alt+Whatever")]);
        assert!(wide.w > style::MIN_WIDTH && wide.w <= style::MAX_WIDTH);
        let huge = lay(&[Row::item(1, "x".repeat(200))]);
        assert_eq!(huge.w, style::MAX_WIDTH);
        // The label is cut to fit, with the room it has.
        let label = huge.rows[0].label.unwrap();
        assert!(
            label.max_width as i32 <= huge.w - 2 * (style::PAD + style::ROW_PAD_X) + 2 * TEXT_PAD
        );
    }

    #[test]
    fn a_label_next_to_a_hint_gets_the_room_left_of_the_hint() {
        let l = lay(&[Row::item(1, "y".repeat(100)).with_shortcut("Ctrl+N")]);
        let (lab, hint) = (l.rows[0].label.unwrap(), l.rows[0].hint.unwrap());
        let label_end = lab.origin[0] + lab.max_width as f32 - TEXT_PAD as f32;
        assert!(label_end + style::HINT_GAP as f32 <= hint.origin[0] + TEXT_PAD as f32 + 0.5);
    }

    #[test]
    fn text_is_centred_in_the_row_and_the_lead_icon_too() {
        let l = lay(&app_menu());
        let item = &l.rows[1];
        let label = item.label.unwrap();
        let img_h = 13 + 5;
        assert_eq!(
            label.origin[1],
            (item.rect.y + (style::ROW_H - img_h) / 2) as f32
        );
        assert_eq!(
            item.lead_rect.y,
            item.rect.y + (style::ROW_H - style::ICON) / 2
        );
    }

    #[test]
    fn everything_scales_with_the_dpi() {
        let a = layout(&app_menu(), 96, &fake);
        let b = layout(&app_menu(), 192, &fake);
        assert_eq!(b.rows[1].rect.h, 2 * a.rows[1].rect.h);
        assert_eq!(b.rows[1].lead_rect.w, 2 * a.rows[1].lead_rect.w);
        assert!(b.w >= 2 * a.w - 4, "{} vs {}", b.w, a.w);
        assert!(b.h > a.h);
    }

    #[test]
    fn an_empty_menu_is_just_the_padding() {
        let l = lay(&MenuModel::default().rows);
        assert_eq!((l.w, l.h), (style::MIN_WIDTH, 2 * style::PAD));
        assert!(l.rows.is_empty() && l.row_at(10, 3).is_none());
    }

    #[test]
    fn a_header_is_text_only_at_the_content_edge() {
        let l = lay(&app_menu());
        let h = &l.rows[0];
        assert_eq!(h.kind, RowKind::Header);
        assert!(h.hint.is_none() && h.chevron.is_none());
        assert_eq!(
            h.label.unwrap().origin[0],
            (style::PAD + style::ROW_PAD_X - TEXT_PAD) as f32
        );
    }
}
