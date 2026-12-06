use super::*;

#[test]
fn the_layout_has_seven_columns_six_rows_and_the_buttons_at_the_right() {
    let l = Layout::new(96, 20);
    // 22 left and right (more room for the grid to breathe), 12 above and below.
    assert_eq!(
        (l.w, l.h),
        (2 * 22 + 7 * 34, 12 + 32 + 4 + 22 + 6 * 30 + 12)
    );
    assert_eq!(l.cell(0, 0).x, 22);
    assert_eq!(
        l.cell(5, 6),
        IRect {
            x: 22 + 6 * 34,
            y: 12 + 32 + 4 + 22 + 5 * 30,
            w: 34,
            h: 30
        }
    );
    assert_eq!(l.cell(5, 6).x + l.cell(5, 6).w, l.w - 22);
    assert_eq!(l.cell(5, 6).y + l.cell(5, 6).h, l.h - 12);
    // The pin is flush right, next left of it, prev left of that, the title takes the rest.
    let (p, n, t) = (
        l.rect(Target::Prev),
        l.rect(Target::Next),
        l.rect(Target::Title),
    );
    assert_eq!(l.pin.x + l.pin.w, l.w - 22);
    assert_eq!(n.x + n.w + 2, l.pin.x);
    assert_eq!(p.x + p.w + 2, n.x);
    assert_eq!((t.x, t.x + t.w + 8), (22, p.x));
    assert_eq!(l.weekday(3).x, l.cell(0, 3).x);
}

#[test]
fn the_pin_button_is_in_the_header_apart_from_every_control() {
    for (dpi, text_w) in [(96, 20), (96, 5000), (144, 30), (192, 20)] {
        let l = Layout::new(dpi, text_w);
        let pin = l.pin;
        assert_eq!(pin.w, px(crate::popover::PIN_BTN, dpi));
        assert!(
            pin.x >= 0 && pin.y >= 0 && pin.x + pin.w <= l.w && pin.y + pin.h <= l.h,
            "inside the glass: {pin:?} in {}x{}",
            l.w,
            l.h
        );
        let (header_top, header_bottom) = (px(PAD, dpi), px(PAD, dpi) + px(HEADER_H, dpi));
        assert!(
            pin.y >= header_top && pin.y + pin.h <= header_bottom,
            "in the header row: {pin:?}"
        );
        let apart = |r: IRect| pin.x >= r.x + r.w || r.x >= pin.x + pin.w;
        for t in [Target::Prev, Target::Next, Target::Title] {
            assert!(apart(l.rect(t)), "{t:?} {:?} touches {pin:?}", l.rect(t));
        }
        // A point on the button is on no calendar control, so the pin's hit test is the wrapper's alone.
        let [x, y] = pin.centre();
        assert_eq!(l.target_at(x as i32, y as i32), None);
    }
}

#[test]
fn a_wide_text_widens_the_columns_and_the_scale_grows_everything() {
    let narrow = Layout::new(96, 20);
    let wide = Layout::new(96, 40);
    assert_eq!(wide.cell(0, 1).x - wide.cell(0, 0).x, 40 + 14);
    assert!(wide.w > narrow.w && wide.h == narrow.h);
    let big = Layout::new(192, 40);
    assert_eq!(big.h, 2 * narrow.h);
    assert_eq!(big.cell(0, 1).x - big.cell(0, 0).x, 2 * 34);
}

#[test]
fn a_very_wide_text_stops_widening_the_columns_at_three_times_the_minimum() {
    let l = Layout::new(96, 5000);
    assert_eq!(l.cell(0, 1).x - l.cell(0, 0).x, 3 * 34);
    assert_eq!(l.w, 2 * 22 + 7 * 3 * 34);
    let big = Layout::new(192, 5000);
    assert_eq!(big.w, 2 * l.w, "the cap scales with the dpi");
}

#[test]
fn pointer_hits_find_the_buttons_the_title_and_the_days() {
    let l = Layout::new(96, 20);
    let c = |t: Target| {
        let [x, y] = l.rect(t).centre();
        (x as i32, y as i32)
    };
    for t in [Target::Prev, Target::Next, Target::Title] {
        let (x, y) = c(t);
        assert_eq!(l.target_at(x, y), Some(t));
    }
    let [x, y] = l.cell(2, 2).centre();
    assert_eq!(
        l.target_at(x as i32, y as i32),
        Some(Target::Day(2, 2)),
        "a day is a target that lights up"
    );
    assert_eq!(l.target_at(-1, 5), None);
}

// --- the locale ---------------------------------------------------------------------------------------------------

#[test]
fn the_first_weekday_comes_from_the_locale() {
    assert_eq!(locale::first_weekday(Some("en-US")), 0, "Sunday");
    assert_eq!(locale::first_weekday(Some("en-GB")), 1, "Monday");
    assert_eq!(locale::first_weekday(Some("fr-FR")), 1);
    assert_eq!(locale::first_weekday(Some("es-ES")), 1);
    assert!(locale::first_weekday(None) < 7);
}

#[test]
fn names_and_title_come_from_the_locale() {
    assert_eq!(locale::weekday_name(Some("en-US"), 0), "Sun");
    assert_eq!(locale::weekday_name(Some("en-US"), 6), "Sat");
    assert_eq!(locale::weekday_name(Some("en-GB"), 1), "Mon");
    assert_eq!(
        locale::month_title(Some("en-US"), 2026, 12),
        "December 2026"
    );
    let fr = locale::month_title(Some("fr-FR"), 2026, 12);
    assert!(fr.starts_with("décembre") && fr.ends_with("2026"), "{fr}");
    assert!(locale::weekday_name(Some("fr-FR"), 1).starts_with("lun"));
    assert!(!locale::month_title(None, 2026, 12).is_empty());
    assert!(!locale::weekday_name(None, 3).is_empty());
}

#[test]
fn the_gregorian_variants_are_told_from_the_other_calendars() {
    for gregorian in [1, 2, 9, 10, 11, 12] {
        assert!(locale::is_gregorian(gregorian), "{gregorian}");
    }
    // Japanese era (3), Taiwan (4), Korean Tangun (5), Hijri (6), Thai Buddhist (7), Hebrew (8), Persian (22), UmAlQura (23).
    for other in [3, 4, 5, 6, 7, 8, 22, 23] {
        assert!(!locale::is_gregorian(other), "{other}");
    }
    assert_eq!(locale::calendar_type(Some("en-US")), 1);
    assert_eq!(locale::calendar_type(Some("th-TH")), 7, "Thai Buddhist");
}

#[test]
fn a_locale_with_its_own_calendar_still_gets_a_title_with_the_gregorian_year() {
    // DATE_YEARMONTH of th-TH would say 2569 (the Buddhist year) over a Gregorian grid.
    let th = locale::month_title(Some("th-TH"), 2026, 12);
    assert!(th.ends_with("2026") && !th.contains("2569"), "{th}");
    assert!(
        th.len() > "2026".len() + 1,
        "the month name is there too: {th}"
    );
    let ar = locale::month_title(Some("ar-SA"), 2026, 12);
    assert!(ar.ends_with("2026") && !ar.contains("1448"), "{ar}");
    // A Gregorian locale keeps its own year-month picture.
    assert_eq!(
        locale::month_title(Some("en-US"), 2026, 12),
        "December 2026"
    );
}
