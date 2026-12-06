use super::*;
use std::cell::Cell as StdCell;

fn d(year: i32, month: u32, day: u32) -> Date {
    Date { year, month, day }
}

// The calendar rule, written out here as the oracle the grid's day arithmetic is checked against.
fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn m(year: i32, month: u32) -> Month {
    Month { year, month }
}

fn days(g: &[[Cell; COLS]; ROWS]) -> Vec<Vec<u32>> {
    g.iter()
        .map(|w| w.iter().map(|c| c.date.day).collect())
        .collect()
}

#[test]
fn weekdays_are_right_for_known_dates() {
    assert_eq!(weekday(1970, 1, 1), 4, "Thursday");
    assert_eq!(weekday(2026, 12, 4), 5, "Friday, the clock's own test date");
    assert_eq!(weekday(2026, 12, 5), 6, "Saturday");
    assert_eq!(weekday(2000, 2, 29), 2, "Tuesday");
    assert_eq!(
        weekday(2023, 1, 1),
        0,
        "Sunday, the date of the weekday names"
    );
    assert_eq!(weekday(1900, 3, 1), 4, "Thursday: 1900 is no leap year");
    assert_eq!(weekday(1601, 1, 1), 1, "Monday");
}

#[test]
fn leap_years_follow_the_gregorian_rule() {
    assert!(is_leap(2024) && is_leap(2000) && is_leap(1600));
    assert!(!is_leap(2026) && !is_leap(1900) && !is_leap(2100));
    assert_eq!(days_in_month(2024, 2), 29);
    assert_eq!(days_in_month(2026, 2), 28);
    assert_eq!(days_in_month(1900, 2), 28);
    assert_eq!(days_in_month(2026, 4), 30);
    assert_eq!(days_in_month(2026, 12), 31);
}

#[test]
fn days_count_both_ways() {
    for (y, mo, da) in [
        (1970, 1, 1),
        (2026, 12, 5),
        (2024, 2, 29),
        (1601, 1, 1),
        (9999, 12, 31),
        (1999, 12, 31),
    ] {
        assert_eq!(civil_from_days(days_from_civil(y, mo, da)), d(y, mo, da));
    }
    assert_eq!(days_from_civil(1970, 1, 2), 1);
    assert_eq!(days_from_civil(1969, 12, 31), -1);
}

#[test]
fn december_2026_starts_on_a_tuesday_in_a_sunday_week() {
    // 1 December 2026 is a Tuesday.
    let g = month_grid(m(2026, 12), 0);
    assert_eq!(days(&g)[0], [29, 30, 1, 2, 3, 4, 5]);
    assert_eq!(days(&g)[4], [27, 28, 29, 30, 31, 1, 2]);
    assert_eq!(days(&g)[5], [3, 4, 5, 6, 7, 8, 9]);
    assert!(!g[0][0].in_month && !g[0][1].in_month && g[0][2].in_month);
    assert_eq!(g[0][0].date, d(2026, 11, 29));
    assert_eq!(g[5][0].date, d(2027, 1, 3));
    assert!(!g[4][5].in_month && !g[5][0].in_month);
}

#[test]
fn the_same_month_in_a_monday_week() {
    let g = month_grid(m(2026, 12), 1);
    assert_eq!(days(&g)[0], [30, 1, 2, 3, 4, 5, 6]);
    assert_eq!(g[0][0].date, d(2026, 11, 30));
    assert_eq!(days(&g)[4], [28, 29, 30, 31, 1, 2, 3]);
    // A Saturday week.
    let g = month_grid(m(2026, 12), 6);
    assert_eq!(days(&g)[0], [28, 29, 30, 1, 2, 3, 4]);
}

#[test]
fn a_month_that_starts_on_the_first_weekday_has_no_days_before_it() {
    // 1 March 2026 is a Sunday; 1 June 2026 a Monday.
    let g = month_grid(m(2026, 3), 0);
    assert_eq!((g[0][0].date, g[0][0].in_month), (d(2026, 3, 1), true));
    let g = month_grid(m(2026, 6), 1);
    assert_eq!((g[0][0].date, g[0][0].in_month), (d(2026, 6, 1), true));
    // ...and one day later it has six before it in a week that starts the day after.
    let g = month_grid(m(2026, 6), 2);
    assert_eq!(g[0][0].date, d(2026, 5, 26));
}

#[test]
fn a_leap_february_has_a_29th_and_a_common_one_does_not() {
    let in_month = |g: &[[Cell; COLS]; ROWS]| g.iter().flatten().filter(|c| c.in_month).count();
    let leap = month_grid(m(2024, 2), 0);
    assert_eq!(in_month(&leap), 29);
    assert!(leap
        .iter()
        .flatten()
        .any(|c| c.in_month && c.date.day == 29));
    let common = month_grid(m(2026, 2), 1);
    assert_eq!(in_month(&common), 28);
    assert!(!common
        .iter()
        .flatten()
        .any(|c| c.in_month && c.date.day == 29));
    // 1 February 2026 is a Sunday: a Monday week has six days before it, and the month ends on a Saturday.
    assert_eq!(common[0][0].date, d(2026, 1, 26));
    assert_eq!(common[4][6].date, d(2026, 3, 1));
}

#[test]
fn every_grid_has_six_full_rows_that_count_up_one_day_at_a_time() {
    for first in 0..7 {
        for (y, mo) in [
            (2026, 2),
            (2026, 12),
            (2024, 2),
            (2021, 2),
            (2027, 8),
            (1601, 1),
            (9999, 12),
        ] {
            let g = month_grid(m(y, mo), first);
            let flat: Vec<Cell> = g.iter().flatten().copied().collect();
            assert_eq!(flat.len(), 42);
            for pair in flat.windows(2) {
                let (a, b) = (pair[0].date, pair[1].date);
                assert_eq!(
                    days_from_civil(b.year, b.month, b.day),
                    days_from_civil(a.year, a.month, a.day) + 1,
                    "{y}-{mo} first {first}"
                );
            }
            assert_eq!(
                flat.iter().filter(|c| c.in_month).count() as u32,
                days_in_month(y, mo)
            );
            // The first column is the first weekday, and the 1st is in the first week.
            assert_eq!(
                weekday(g[0][0].date.year, g[0][0].date.month, g[0][0].date.day),
                first
            );
            assert!(
                g[0].iter().any(|c| c.in_month && c.date.day == 1),
                "{y}-{mo} first {first}"
            );
        }
    }
}

#[test]
fn a_five_week_month_still_has_six_rows() {
    // February 2026 in a Sunday week fits in four rows; the fifth and sixth hold March.
    let g = month_grid(m(2026, 2), 0);
    assert!(g[4].iter().all(|c| !c.in_month) && g[5].iter().all(|c| !c.in_month));
    assert_eq!(g[4][0].date, d(2026, 3, 1));
}

#[test]
fn months_step_over_the_year_ends_and_stay_inside_the_formats_range() {
    assert_eq!(m(2026, 12).plus(1), m(2027, 1));
    assert_eq!(m(2026, 1).plus(-1), m(2025, 12));
    assert_eq!(m(2026, 5).plus(-17), m(2024, 12));
    assert_eq!(m(2026, 5).plus(0), m(2026, 5));
    assert_eq!(m(1601, 1).plus(-1), m(1601, 1));
    assert_eq!(m(9999, 12).plus(1), m(9999, 12));
    assert_eq!(m(9999, 11).plus(5), m(9999, 12));
}

#[test]
fn navigation_and_today() {
    let mut s = State::new(d(2026, 12, 5), 0);
    assert_eq!(s.shown, m(2026, 12));
    assert!(!s.can_go_today());
    assert!(!s.go_today(), "already there");
    assert!(s.step(1));
    assert_eq!(s.shown, m(2027, 1));
    assert!(s.can_go_today());
    assert!(s.step(-1) && s.step(-1));
    assert_eq!(s.shown, m(2026, 11));
    assert!(s.go_today());
    assert_eq!(s.shown, m(2026, 12));
    // At the end of the range a step changes nothing.
    let mut end = State::new(d(9999, 12, 1), 0);
    assert!(!end.step(1));
    let mut start = State::new(d(1601, 1, 1), 0);
    assert!(!start.step(-1));
}

#[test]
fn the_view_follows_midnight_only_from_todays_month() {
    let mut s = State::new(d(2026, 12, 31), 1);
    assert!(
        !s.set_today(d(2026, 12, 31)),
        "the same day: nothing to draw"
    );
    assert!(s.set_today(d(2027, 1, 1)));
    assert_eq!(
        s.shown,
        m(2027, 1),
        "it was showing the old today's month, so it moves on"
    );
    // Another month on view: only the highlight moves.
    let mut s = State::new(d(2026, 12, 31), 1);
    s.step(-3);
    assert!(s.set_today(d(2027, 1, 1)));
    assert_eq!(s.shown, m(2026, 9));
    assert_eq!(s.today, d(2027, 1, 1));
    // The same month, the next day.
    let mut s = State::new(d(2026, 12, 4), 1);
    assert!(s.set_today(d(2026, 12, 5)));
    assert_eq!(s.shown, m(2026, 12));
}

#[test]
fn the_midnight_timer_lands_just_after_the_boundary() {
    assert_eq!(
        ms_until_midnight(0, 0, 0, 0),
        86_400_000 + 50,
        "right on midnight: a whole day away"
    );
    assert_eq!(ms_until_midnight(23, 59, 59, 999), 1 + 50);
    assert_eq!(ms_until_midnight(12, 0, 0, 0), 43_200_000 + 50);
    assert_eq!(
        ms_until_midnight(21, 42, 7, 250),
        86_400_000 - 78_127_250 + 50
    );
    // Bad input stays in range.
    assert!(ms_until_midnight(30, 99, 99, 9999) >= 1);
}

// --- the layout ---------------------------------------------------------------------------------------------------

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

// --- the content --------------------------------------------------------------------------------------------------

thread_local! {
    static TODAY: StdCell<Date> = const { StdCell::new(Date { year: 2026, month: 12, day: 5 }) };
    static MS: StdCell<u32> = const { StdCell::new(1000) };
}

fn fixed_now() -> Now {
    Now {
        today: TODAY.with(StdCell::get),
        ms_to_midnight: MS.with(StdCell::get),
    }
}

fn work() -> Rect {
    Rect {
        left: 0,
        top: 37,
        right: 1920,
        bottom: 1080 - 85,
    }
}

fn clock_anchor() -> Anchor {
    Anchor::Below(Rect {
        left: 1700,
        top: 5,
        right: 1820,
        bottom: 32,
    })
}

fn calendar() -> Calendar {
    TODAY.with(|t| t.set(d(2026, 12, 5)));
    MS.with(|t| t.set(1000));
    Calendar::with(
        clock_anchor(),
        work(),
        96,
        Some("en-GB"),
        fixed_now,
        fixed_measure,
    )
}

/// Half an em per character: no GDI (measuring on parallel test threads is not stable).
fn fixed_measure(s: &str, style: &TextStyle) -> (i32, i32) {
    (
        s.chars().count() as i32 * style.px as i32 / 2 + 4,
        style.px as i32 + 5,
    )
}

/// The centre of `t` on the screen.
fn centre(c: &Calendar, t: Target) -> (i32, i32) {
    let [x, y] = c.layout.rect(t).centre();
    (c.glass.left + x as i32, c.glass.top + y as i32)
}

fn click(c: &mut Calendar, t: Target) -> Reply {
    let (x, y) = centre(c, t);
    c.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    c.event(Event::MouseUp {
        x,
        y,
        primary: true,
    })
}

#[test]
fn it_opens_on_todays_month_in_the_locales_week_under_the_clock() {
    let c = calendar();
    assert_eq!(c.state.shown, m(2026, 12));
    assert_eq!(c.state.first_weekday, 1, "en-GB: Monday");
    assert_eq!(c.names, ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]);
    assert_eq!(c.max_levels(), 1);
    // Under the clock, pushed in at the right edge of the work area.
    assert_eq!(c.glass.top, 32 + style::ANCHOR_GAP);
    assert_eq!(c.glass.right, 1920);
    assert_eq!(
        (c.glass.width(), c.glass.height()),
        (c.layout.w, c.layout.h)
    );
}

#[test]
fn the_plan_is_one_glass_with_the_menus_radius_and_film() {
    let mut c = calendar();
    let plans = c.plan();
    assert_eq!(plans.len(), 1);
    assert_eq!(
        (plans[0].glass, plans[0].radius, plans[0].margin),
        (c.glass, style::RADIUS, style::MARGIN)
    );
}

#[test]
fn the_buttons_and_the_keys_change_the_month() {
    let mut c = calendar();
    assert!(click(&mut c, Target::Next).redraw);
    assert_eq!(c.state.shown, m(2027, 1));
    assert!(click(&mut c, Target::Prev).redraw && click(&mut c, Target::Prev).redraw);
    assert_eq!(c.state.shown, m(2026, 11));
    for (vk, month) in [
        (VK_RIGHT, m(2026, 12)),
        (VK_NEXT, m(2027, 1)),
        (VK_DOWN, m(2027, 2)),
        (VK_LEFT, m(2027, 1)),
        (VK_PRIOR, m(2026, 12)),
        (VK_UP, m(2026, 11)),
    ] {
        let r = c.event(Event::Key(vk));
        assert!(r.redraw && !r.close, "{vk:#x}");
        assert_eq!(c.state.shown, month, "{vk:#x}");
    }
    assert!(
        !c.event(Event::Key(0x41)).redraw,
        "another key does nothing"
    );
}

#[test]
fn a_click_on_the_pin_button_pins_and_a_click_on_next_still_changes_the_month() {
    let c = calendar();
    let at = |c: &Calendar, r: IRect| (c.glass.left + r.x + r.w / 2, c.glass.top + r.y + r.h / 2);
    let (pin_at, next_at) = (at(&c, c.layout.pin), at(&c, c.layout.rect(Target::Next)));
    let mut p = super::super::pin::Pin::new(c, false);
    p.event(Event::MouseDown {
        x: pin_at.0,
        y: pin_at.1,
        primary: true,
    });
    p.event(Event::MouseUp {
        x: pin_at.0,
        y: pin_at.1,
        primary: true,
    });
    assert_eq!(p.take_pin_request(), Some(true));
    p.event(Event::MouseDown {
        x: next_at.0,
        y: next_at.1,
        primary: true,
    });
    assert!(
        p.event(Event::MouseUp {
            x: next_at.0,
            y: next_at.1,
            primary: true
        })
        .redraw
    );
    assert_eq!(
        p.take_pin_request(),
        None,
        "next is the calendar's own button"
    );
    // The calendar keeps its midnight timer while pinned, and the pin forwards it.
    assert!(matches!(p.opened(), TimerRequest::Arm(_)));
}

#[test]
fn today_returns_by_title_home_or_t_and_the_title_is_no_button_on_todays_month() {
    let mut c = calendar();
    // On today's month the title is not a target: no hover plate, no click.
    let (x, y) = centre(&c, Target::Title);
    assert!(!c.event(Event::MouseMove { x, y }).redraw);
    assert_eq!(c.hover, None);
    assert!(!click(&mut c, Target::Title).redraw);
    // Away from it, the title is a button.
    c.event(Event::Key(VK_RIGHT));
    c.event(Event::Key(VK_RIGHT));
    assert!(c.event(Event::MouseMove { x, y }).redraw);
    assert_eq!(c.hover, Some(Target::Title));
    assert!(click(&mut c, Target::Title).redraw);
    assert_eq!(c.state.shown, m(2026, 12));
    c.event(Event::Key(VK_LEFT));
    assert!(c.event(Event::Key(VK_HOME)).redraw);
    assert_eq!(c.state.shown, m(2026, 12));
    c.event(Event::Key(VK_LEFT));
    assert!(c.event(Event::Char('t')).redraw);
    assert_eq!(c.state.shown, m(2026, 12));
    assert!(!c.event(Event::Char('T')).redraw, "already there");
    assert!(!c.event(Event::Char('x')).redraw);
}

#[test]
fn a_click_needs_the_press_and_the_release_on_the_same_button() {
    let mut c = calendar();
    let (px_, py_) = centre(&c, Target::Prev);
    let (nx, ny) = centre(&c, Target::Next);
    c.event(Event::MouseDown {
        x: px_,
        y: py_,
        primary: true,
    });
    let r = c.event(Event::MouseUp {
        x: nx,
        y: ny,
        primary: true,
    });
    assert!(
        r.redraw,
        "released on another button: only the pressed plate goes"
    );
    assert_eq!(c.state.shown, m(2026, 12), "no click");
    assert!(
        !c.event(Event::MouseUp {
            x: px_,
            y: py_,
            primary: true
        })
        .redraw,
        "no press, no click"
    );
    c.event(Event::MouseDown {
        x: px_,
        y: py_,
        primary: false,
    });
    assert!(
        !c.event(Event::MouseUp {
            x: px_,
            y: py_,
            primary: false
        })
        .redraw,
        "only the primary button clicks"
    );
    assert_eq!(c.state.shown, m(2026, 12));
    // The pressed plate never stays: the other button's release and a lost capture both clear it.
    c.event(Event::MouseDown {
        x: px_,
        y: py_,
        primary: true,
    });
    assert!(
        c.event(Event::MouseUp {
            x: px_,
            y: py_,
            primary: false
        })
        .redraw
    );
    assert_eq!(
        (c.pressed, c.state.shown),
        (None, m(2026, 12)),
        "the other button does not click"
    );
    c.event(Event::MouseDown {
        x: px_,
        y: py_,
        primary: true,
    });
    assert!(c.event(Event::CaptureLost).redraw);
    assert_eq!(c.pressed, None);
    assert!(!c.event(Event::CaptureLost).redraw);
}

#[test]
fn hover_follows_the_pointer_and_leaving_clears_it() {
    let mut c = calendar();
    let (x, y) = centre(&c, Target::Next);
    assert!(c.event(Event::MouseMove { x, y }).redraw);
    assert_eq!(c.hover, Some(Target::Next));
    assert!(
        !c.event(Event::MouseMove { x, y }).redraw,
        "the same button again"
    );
    assert!(
        c.event(Event::MouseMove {
            x: c.glass.left + 3,
            y: c.glass.bottom - 3
        })
        .redraw
    );
    assert_eq!(c.hover, None);
}

#[test]
fn a_day_cell_lights_under_the_pointer_and_does_nothing_when_clicked() {
    let mut c = calendar();
    let target = |row: usize, col: usize| Target::Day(row, col);
    // The centre of every cell of the grid is its own target; the plate sits inside the cell.
    for row in 0..ROWS {
        for col in 0..COLS {
            let cell = c.layout.cell(row, col);
            let [cx, cy] = cell.centre();
            assert_eq!(
                c.layout.target_at(cx as i32, cy as i32),
                Some(target(row, col)),
                "{row},{col}"
            );
            let plate = c.layout.rect(target(row, col));
            assert!(
                plate.x > cell.x
                    && plate.y > cell.y
                    && plate.x + plate.w < cell.x + cell.w
                    && plate.y + plate.h < cell.y + cell.h
            );
        }
    }
    // Around the grid there is no day.
    let l = c.layout;
    assert_eq!(
        l.target_at(l.pad_x - 1, l.grid_y + 5),
        None,
        "left of the grid"
    );
    assert_eq!(
        l.target_at(l.w - l.pad_x, l.grid_y + 5),
        None,
        "right of the grid"
    );
    assert_eq!(
        l.target_at(l.pad_x + 5, l.grid_y - 1),
        None,
        "the weekday names are no target"
    );
    assert_eq!(
        l.target_at(l.pad_x + 5, l.grid_y + ROWS as i32 * l.row_h),
        None,
        "below the grid"
    );
    // Hover, press, release: lights and stays the hover plate (a day does nothing, so it never goes "pressed"); the
    // month does not move.
    let (x, y) = {
        let [cx, cy] = l.cell(2, 3).centre();
        (c.glass.left + cx as i32, c.glass.top + cy as i32)
    };
    assert!(c.event(Event::MouseMove { x, y }).redraw);
    assert_eq!(c.hover, Some(target(2, 3)));
    assert!(
        !c.event(Event::MouseDown {
            x,
            y,
            primary: true
        })
        .redraw,
        "no pressed colour on a day"
    );
    assert_eq!(c.pressed, None);
    assert!(
        !c.event(Event::MouseUp {
            x,
            y,
            primary: true
        })
        .redraw
    );
    assert_eq!((c.pressed, c.state.shown), (None, m(2026, 12)));
    // The buttons keep their own boxes where they overlap nothing of the grid.
    assert_eq!(
        l.target_at(l.rect(Target::Next).x + 1, l.rect(Target::Next).y + 1),
        Some(Target::Next)
    );
}

#[test]
fn the_popover_is_centred_under_the_clock_and_pushed_into_the_work_area() {
    let item = Rect {
        left: 900,
        top: 5,
        right: 1020,
        bottom: 32,
    };
    TODAY.with(|t| t.set(d(2026, 12, 5)));
    let c = Calendar::with(
        Anchor::BelowCentred(item),
        work(),
        96,
        Some("en-GB"),
        fixed_now,
        fixed_measure,
    );
    assert_eq!(
        c.glass.left + c.glass.right,
        item.left + item.right,
        "centred on the clock"
    );
    assert_eq!(c.glass.top, 32 + style::ANCHOR_GAP);
    let edge = Calendar::with(
        Anchor::BelowCentred(Rect {
            left: 1880,
            top: 5,
            right: 1916,
            bottom: 32,
        }),
        work(),
        96,
        Some("en-GB"),
        fixed_now,
        fixed_measure,
    );
    assert_eq!(edge.glass.right, 1920);
}

#[test]
fn escape_closes_and_nothing_else_does() {
    let mut c = calendar();
    assert!(c.event(Event::Key(VK_ESCAPE)).close);
    let mut c = calendar();
    for e in [
        Event::Key(VK_LEFT),
        Event::Char('q'),
        Event::Timer,
        Event::MouseMove { x: 0, y: 0 },
    ] {
        assert!(!c.event(e).close, "{e:?}");
    }
}

#[test]
fn the_timer_is_armed_for_midnight_when_the_popover_opens_and_after_every_tick() {
    let mut c = calendar();
    MS.with(|t| t.set(4_000_000));
    assert_eq!(c.opened(), TimerRequest::Arm(4_000_000));
    // Events other than the timer leave it alone.
    assert_eq!(c.event(Event::Key(VK_RIGHT)).timer, TimerRequest::Keep);
    assert_eq!(
        c.event(Event::MouseMove { x: 0, y: 0 }).timer,
        TimerRequest::Keep
    );
    // Midnight: the date moves on, the view follows (it was on the current month), and the timer is armed again.
    c.event(Event::Key(VK_LEFT)); // back on today's month
    MS.with(|t| t.set(86_400_050));
    TODAY.with(|t| t.set(d(2027, 1, 1)));
    let r = c.event(Event::Timer);
    assert!(r.redraw, "the highlight moved");
    assert_eq!(r.timer, TimerRequest::Arm(86_400_050));
    assert_eq!(c.state.today, d(2027, 1, 1));
    assert_eq!(c.state.shown, m(2027, 1));
}

#[test]
fn a_timer_that_fires_early_changes_nothing_and_arms_again() {
    let mut c = calendar();
    MS.with(|t| t.set(300));
    let r = c.event(Event::Timer);
    assert!(!r.redraw);
    assert_eq!(r.timer, TimerRequest::Arm(300));
}

#[test]
fn a_late_timer_is_made_up_by_the_next_key_or_click() {
    let mut c = calendar();
    TODAY.with(|t| t.set(d(2026, 12, 6)));
    assert!(
        !c.event(Event::MouseMove { x: 0, y: 0 }).redraw,
        "pointer moves do not read the clock"
    );
    assert_eq!(c.state.today, d(2026, 12, 5));
    assert!(
        c.event(Event::Key(VK_ESCAPE + 1)).redraw,
        "any other event does"
    );
    assert_eq!(c.state.today, d(2026, 12, 6));
}

#[test]
fn a_time_change_moves_today_and_arms_the_timer_for_the_new_midnight() {
    let mut c = calendar();
    let r = c.time_changed();
    assert!(!r.redraw, "same day");
    assert_eq!(r.timer, TimerRequest::Arm(1000));
    TODAY.with(|t| t.set(d(2027, 1, 1)));
    MS.with(|t| t.set(7_000));
    let r = c.time_changed();
    assert!(r.redraw && !r.close);
    assert_eq!(r.timer, TimerRequest::Arm(7_000));
    assert_eq!((c.state.today, c.state.shown), (d(2027, 1, 1), m(2027, 1)));
}

#[test]
fn a_label_is_measured_once_per_text_and_style() {
    thread_local! {
        static CALLS: StdCell<u32> = const { StdCell::new(0) };
    }
    fn counting(s: &str, style: &TextStyle) -> (i32, i32) {
        CALLS.with(|c| c.set(c.get() + 1));
        fixed_measure(s, style)
    }
    let mut c = calendar();
    c.measure = counting;
    CALLS.with(|n| n.set(0));
    let style = TextStyle::regular(13);
    assert_eq!(c.size_of("15", &style), fixed_measure("15", &style));
    assert_eq!(c.size_of("15", &style), fixed_measure("15", &style));
    assert_eq!(CALLS.with(StdCell::get), 1);
    c.size_of("15", &TextStyle::semibold(13));
    c.size_of("16", &style);
    assert_eq!(
        CALLS.with(StdCell::get),
        3,
        "another style or text is another label"
    );
}

#[test]
fn the_title_follows_the_shown_month_in_the_locale() {
    let mut c = calendar();
    assert_eq!(c.title_text(), "December 2026");
    c.event(Event::Key(VK_RIGHT));
    assert_eq!(c.title_text(), "January 2027");
    assert_eq!(c.title.as_ref().map(|(mo, _)| *mo), Some(m(2027, 1)));
}
