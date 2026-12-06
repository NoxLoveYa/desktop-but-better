use super::date::{civil_from_days, days_from_civil, month_grid, weekday, Cell};
use super::*;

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

mod layout;
mod popover;
