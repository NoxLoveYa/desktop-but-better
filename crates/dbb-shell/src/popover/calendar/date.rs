//! The date maths of the calendar: days, months, the six-week grid and the shown-month state.

use super::{COLS, MAX_YEAR, MIN_YEAR, ROWS};

/// A day of the Gregorian calendar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Date {
    pub year: i32,
    /// 1 to 12.
    pub month: u32,
    /// 1 to 31.
    pub day: u32,
}

/// A month of a year.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Month {
    pub year: i32,
    /// 1 to 12.
    pub month: u32,
}

impl Month {
    pub fn of(d: Date) -> Self {
        Self {
            year: d.year,
            month: d.month,
        }
    }

    /// The month `delta` months away, held inside the years the system formats (the ends stay where they are).
    pub fn plus(self, delta: i32) -> Self {
        let index = i64::from(self.year) * 12 + i64::from(self.month) - 1 + i64::from(delta);
        let (year, month) = (index.div_euclid(12), index.rem_euclid(12) + 1);
        match i32::try_from(year) {
            Ok(y) if (MIN_YEAR..=MAX_YEAR).contains(&y) => Self {
                year: y,
                month: month as u32,
            },
            _ if delta < 0 => Self {
                year: MIN_YEAR,
                month: 1,
            },
            _ => Self {
                year: MAX_YEAR,
                month: 12,
            },
        }
    }
}

/// Days since 1970-01-01 (negative before it).
pub(super) fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (i64::from(month) + 9) % 12; // March = 0
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The day `days` after 1970-01-01.
pub(super) fn civil_from_days(days: i64) -> Date {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    Date {
        year: year as i32,
        month: month as u32,
        day: day as u32,
    }
}

/// The weekday of a day, 0 = Sunday.
pub fn weekday(year: i32, month: u32, day: u32) -> u32 {
    // 1970-01-01 was a Thursday.
    (days_from_civil(year, month, day) + 4).rem_euclid(7) as u32
}

/// One cell of the month grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub date: Date,
    /// The day belongs to the month the grid is for (the others are the neighbours' days that fill the weeks).
    pub in_month: bool,
}

/// The six weeks of `month`, row by row, each starting on `first_weekday` (0 = Sunday, 1 = Monday, ... 6 = Saturday).
/// The days before the 1st and after the last belong to the neighbouring months.
pub fn month_grid(month: Month, first_weekday: u32) -> [[Cell; COLS]; ROWS] {
    let first = days_from_civil(month.year, month.month, 1);
    let lead = (i64::from(weekday(month.year, month.month, 1)) - i64::from(first_weekday % 7))
        .rem_euclid(7);
    let start = first - lead;
    let blank = Cell {
        date: Date {
            year: month.year,
            month: month.month,
            day: 1,
        },
        in_month: true,
    };
    let mut grid = [[blank; COLS]; ROWS];
    for (i, cell) in grid.iter_mut().flatten().enumerate() {
        let date = civil_from_days(start + i as i64);
        *cell = Cell {
            date,
            in_month: date.year == month.year && date.month == month.month,
        };
    }
    grid
}

/// Milliseconds from the given time of day to just after the next midnight. Never 0.
pub fn ms_until_midnight(hour: u16, minute: u16, second: u16, millisecond: u16) -> u32 {
    const DAY_MS: u32 = 86_400_000;
    // A margin so the timer fires after the boundary, not just before it.
    const MARGIN_MS: u32 = 50;
    let into = ((u32::from(hour).min(23) * 60 + u32::from(minute).min(59)) * 60
        + u32::from(second).min(59))
        * 1000
        + u32::from(millisecond).min(999);
    DAY_MS - into + MARGIN_MS
}

/// Which month is shown, and what today is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    pub today: Date,
    pub shown: Month,
    /// 0 = Sunday.
    pub first_weekday: u32,
}

impl State {
    pub fn new(today: Date, first_weekday: u32) -> Self {
        Self {
            today,
            shown: Month::of(today),
            first_weekday: first_weekday % 7,
        }
    }

    /// Shows the month `delta` months away. `true` when the month changed.
    pub fn step(&mut self, delta: i32) -> bool {
        let before = self.shown;
        self.shown = self.shown.plus(delta);
        self.shown != before
    }

    /// Back to the month of today. `true` when that changed the month.
    pub fn go_today(&mut self) -> bool {
        let before = self.shown;
        self.shown = Month::of(self.today);
        self.shown != before
    }

    /// The month shown is not today's: "today" has somewhere to go.
    pub fn can_go_today(&self) -> bool {
        self.shown != Month::of(self.today)
    }

    /// The date moved on (midnight). The view follows when it was on the old today's month. `true` when something shown
    /// changed.
    pub fn set_today(&mut self, today: Date) -> bool {
        if today == self.today {
            return false;
        }
        let following = !self.can_go_today();
        self.today = today;
        if following {
            self.shown = Month::of(today);
        }
        true
    }

    pub fn grid(&self) -> [[Cell; COLS]; ROWS] {
        month_grid(self.shown, self.first_weekday)
    }
}
