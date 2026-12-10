use super::*;
use crate::apps::icons::IconKey;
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
        l.rows[1].label.unwrap().origin[0] > (style::PAD + style::ROW_PAD_X + style::ICON) as f32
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
    let wide =
        lay(&[Row::item(1, "A rather long label for a menu row")
            .with_shortcut("Ctrl+Shift+Alt+Whatever")]);
    assert!(wide.w > style::MIN_WIDTH && wide.w <= style::MAX_WIDTH);
    let huge = lay(&[Row::item(1, "x".repeat(200))]);
    assert_eq!(huge.w, style::MAX_WIDTH);
    // The label is cut to fit, with the room it has.
    let label = huge.rows[0].label.unwrap();
    assert!(label.max_width as i32 <= huge.w - 2 * (style::PAD + style::ROW_PAD_X) + 2 * TEXT_PAD);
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

#[test]
fn an_image_row_makes_the_leading_column_and_is_as_high_as_any_row() {
    let key = || IconKey::for_type("docx", 16).unwrap();
    let plain = lay(&[Row::item(1, "Report"), Row::item(2, "Notes")]);
    let rows = [
        Row::item(1, "Report").with_image(key()),
        Row::item(2, "Notes"),
    ];
    let l = lay(&rows);
    assert_eq!(l.rows[0].lead, Lead::Image(Glyph::File), "a page stands in");
    assert_eq!(l.rows[1].lead, Lead::None, "no icon here, the column stays");
    let lead = style::PAD + style::ROW_PAD_X;
    assert_eq!(l.rows[0].lead_rect.x, lead);
    assert_eq!(
        (l.rows[0].lead_rect.w, l.rows[0].lead_rect.h),
        (style::ICON, style::ICON)
    );
    assert_eq!(
        l.rows[0].label.unwrap().origin[0],
        l.rows[1].label.unwrap().origin[0]
    );
    assert_eq!(
        l.rows[0].label.unwrap().origin[0],
        plain.rows[0].label.unwrap().origin[0] + (style::ICON + style::ICON_GAP) as f32
    );
    assert_eq!(
        l.rows[0].rect.h, plain.rows[0].rect.h,
        "an image row is not taller than a plain one"
    );
    assert_eq!(l.h, plain.h, "so the glass keeps its height");
}

#[test]
fn an_image_row_keeps_its_own_glyph_as_the_placeholder() {
    let key = IconKey::for_type("docx", 16).unwrap();
    let l = lay(&[Row::item(1, "Projects")
        .with_image(key.clone())
        .with_glyph(Glyph::Folder)]);
    assert_eq!(l.rows[0].lead, Lead::Image(Glyph::Folder));
    let l = lay(&[Row::item(1, "Projects").with_image(key).checked(true)]);
    assert_eq!(l.rows[0].lead, Lead::Check, "a check mark wins");
}

#[test]
fn context_rows_add_neither_a_chevron_nor_width() {
    let plain = lay(&[Row::item(1, "Report")]);
    let l = lay(&[Row::item(1, "Report").with_context(vec![Row::item(2, "A much longer label")])]);
    assert_eq!(l.rows[0].chevron, None);
    assert_eq!(l.w, plain.w);
}
