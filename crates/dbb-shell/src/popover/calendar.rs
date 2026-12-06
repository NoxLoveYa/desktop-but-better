//! The calendar popover (docs/visual-design.md 2 and 4, W12): a month grid under the clock. Weeks start on the locale's
//! first weekday (`LOCALE_IFIRSTDAYOFWEEK`), the names and the title come from the locale, today sits in the accent,
//! the days of the neighbouring months are dimmed. Previous/next month by the buttons or the arrow and Page keys, "today"
//! by a click on the title or Home or T, Esc closes.
//!
//! Three layers: the date maths ([`month_grid`], [`State`]) and the boxes ([`Layout`]) are pure and unit-tested; the
//! locale readers (`locale`) call Windows; [`Calendar`] is the `popup::Content`. The grid always has six rows, so the
//! popover never changes size when a month is shown. One timer is armed, for midnight; nothing else runs while it is
//! open.

use dbb_glass::{Alpha, Fill, RectF};
use dbb_win::{
    backdrop::Rect,
    glyph::{self, Glyph},
    text::TextStyle,
};

use super::{
    accent, measure, pin::Pinnable, pin_box, plan as plan_of, put_text, put_text_centred, IRect,
    Measurer, VK_DOWN, VK_ESCAPE, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RIGHT, VK_UP, Z_ICON,
    Z_MARK, Z_PLATE,
};
use crate::glass_window::{GlassWindow, Look, QuadSpec};
use crate::menu::style::{self, px, Hc};
use crate::popup::{place, Anchor, CloseReason, Content, Event, Plan, Reply, TimerRequest};

// Sizes at 100 % scale, in device pixels [U: taste]; the glass, its radius and its film are the menus'.
/// Space between the glass edge and the content, above and below.
const PAD: i32 = 12;
/// Space between the glass edge and the content, left and right: more than above and below, so the grid breathes.
const PAD_X: i32 = 22;
/// The header row (title and the two buttons), and the square buttons in it.
const HEADER_H: i32 = 32;
const BUTTON: i32 = 28;
const BUTTON_GAP: i32 = 2;
/// Space between the title and the buttons.
const TITLE_GAP: i32 = 8;
/// Space between the header and the weekday names.
const HEADER_GAP: i32 = 4;
const WEEKDAY_H: i32 = 22;
const DAY_H: i32 = 30;
/// A day column is at least this wide, and wider than its widest text by this much.
const COL_MIN: i32 = 34;
const COL_PAD: i32 = 14;
/// ...and at most this many times `COL_MIN` wide: a very long weekday name is cut instead of widening the popover.
const COL_MAX_FACTOR: i32 = 3;
/// The chevron glyphs.
const ICON: i32 = 16;
/// The today disc is this much smaller than its cell.
const TODAY_INSET: i32 = 3;
/// The hover plate of a day is this much smaller than its cell.
const DAY_PLATE_INSET: i32 = 2;
const DAY_PX: u32 = style::LABEL_PX;
const WEEKDAY_PX: u32 = style::HEADER_PX;
const TITLE_PX: u32 = style::LABEL_PX + 1;

pub const ROWS: usize = 6;
pub const COLS: usize = 7;
/// The years `GetDateFormatEx` accepts, and the ones the calendar shows.
const MIN_YEAR: i32 = 1601;
const MAX_YEAR: i32 = 9999;

// --- the date maths -------------------------------------------------------------------------------------------------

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
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (i64::from(month) + 9) % 12; // March = 0
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The day `days` after 1970-01-01.
fn civil_from_days(days: i64) -> Date {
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

// --- the boxes --------------------------------------------------------------------------------------------------------

/// What the pointer can press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Prev,
    Next,
    /// The month title: back to today's month.
    Title,
    /// The day cell of grid row and column: it lights under the pointer (and does nothing when clicked).
    Day(usize, usize),
}

/// Where everything is, in glass pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    col_w: i32,
    /// The left edge of the content (the right edge is as far from `w`).
    pad_x: i32,
    weekday_y: i32,
    weekday_h: i32,
    grid_y: i32,
    row_h: i32,
    plate_inset: i32,
    prev: IRect,
    next: IRect,
    title: IRect,
    /// The pin button, at the right end of the header, after the month buttons.
    pub pin: IRect,
}

impl Layout {
    /// `text_w`: the widest of a day number and a weekday name, in device pixels.
    pub fn new(dpi: u32, text_w: i32) -> Self {
        let (pad, pad_x) = (px(PAD, dpi), px(PAD_X, dpi));
        let col_min = px(COL_MIN, dpi);
        let col_w = col_min
            .max(text_w + px(COL_PAD, dpi))
            .min(col_min * COL_MAX_FACTOR);
        let w = 2 * pad_x + COLS as i32 * col_w;
        let button = px(BUTTON, dpi);
        let header_h = px(HEADER_H, dpi);
        let button_y = pad + (header_h - button) / 2;
        let pin = pin_box(
            IRect {
                x: pad_x,
                y: pad,
                w: w - 2 * pad_x,
                h: header_h,
            },
            dpi,
        );
        let next = IRect {
            x: pin.x - px(BUTTON_GAP, dpi) - button,
            y: button_y,
            w: button,
            h: button,
        };
        let prev = IRect {
            x: next.x - px(BUTTON_GAP, dpi) - button,
            ..next
        };
        let title = IRect {
            x: pad_x,
            y: button_y,
            w: (prev.x - px(TITLE_GAP, dpi) - pad_x).max(0),
            h: button,
        };
        let weekday_y = pad + header_h + px(HEADER_GAP, dpi);
        let weekday_h = px(WEEKDAY_H, dpi);
        let row_h = px(DAY_H, dpi);
        let grid_y = weekday_y + weekday_h;
        let plate_inset = px(DAY_PLATE_INSET, dpi);
        Self {
            w,
            h: grid_y + ROWS as i32 * row_h + pad,
            col_w,
            pad_x,
            weekday_y,
            weekday_h,
            grid_y,
            row_h,
            plate_inset,
            prev,
            next,
            title,
            pin,
        }
    }

    /// The box of a target (a day's plate sits `plate_inset` inside its cell, so neighbouring plates do not touch).
    pub fn rect(&self, target: Target) -> IRect {
        match target {
            Target::Prev => self.prev,
            Target::Next => self.next,
            Target::Title => self.title,
            Target::Day(row, col) => {
                let c = self.cell(row, col);
                IRect {
                    x: c.x + self.plate_inset,
                    y: c.y + self.plate_inset,
                    w: (c.w - 2 * self.plate_inset).max(1),
                    h: (c.h - 2 * self.plate_inset).max(1),
                }
            }
        }
    }

    pub fn weekday(&self, col: usize) -> IRect {
        IRect {
            x: self.pad_x + col as i32 * self.col_w,
            y: self.weekday_y,
            w: self.col_w,
            h: self.weekday_h,
        }
    }

    pub fn cell(&self, row: usize, col: usize) -> IRect {
        IRect {
            x: self.pad_x + col as i32 * self.col_w,
            y: self.grid_y + row as i32 * self.row_h,
            w: self.col_w,
            h: self.row_h,
        }
    }

    /// The button, the title or the day cell at a point of the glass.
    pub fn target_at(&self, x: i32, y: i32) -> Option<Target> {
        if let Some(t) = [Target::Prev, Target::Next, Target::Title]
            .into_iter()
            .find(|t| self.rect(*t).contains(x, y))
        {
            return Some(t);
        }
        let (dx, dy) = (x - self.pad_x, y - self.grid_y);
        if dx < 0 || dy < 0 || self.col_w <= 0 || self.row_h <= 0 {
            return None;
        }
        let (col, row) = ((dx / self.col_w) as usize, (dy / self.row_h) as usize);
        (col < COLS && row < ROWS).then_some(Target::Day(row, col))
    }
}

// --- the locale ---------------------------------------------------------------------------------------------------------

/// What Windows knows about the user's locale. `locale` `None` is the user's own (with their overrides); `Some("en-GB")`
/// is that locale as the system has it, for tests.
mod locale {
    use windows::{
        core::PCWSTR,
        Win32::{
            Foundation::SYSTEMTIME,
            Globalization::{
                GetCalendarInfoEx, GetDateFormatEx, GetLocaleInfoEx, CAL_GREGORIAN,
                CAL_SMONTHNAME1, DATE_YEARMONTH, ENUM_DATE_FORMATS_FLAGS, LOCALE_ICALENDARTYPE,
                LOCALE_IFIRSTDAYOFWEEK, LOCALE_NOUSEROVERRIDE,
            },
        },
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn text(buf: &[u16], n: i32) -> Option<String> {
        let n = usize::try_from(n).ok().filter(|n| *n > 1)?;
        Some(String::from_utf16_lossy(&buf[..(n - 1).min(buf.len())]))
    }

    /// The first day of the week, 0 = Sunday (Windows counts 0 = Monday to 6 = Sunday). Sunday when it cannot be read.
    pub fn first_weekday(locale: Option<&str>) -> u32 {
        let name = locale.map(wide);
        let name = name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr()));
        let flags = LOCALE_IFIRSTDAYOFWEEK
            | if locale.is_some() {
                LOCALE_NOUSEROVERRIDE
            } else {
                0
            };
        let mut buf = [0u16; 8];
        // SAFETY: the locale name and `buf` are live for the call; the call writes at most `buf.len()` units.
        let n = unsafe { GetLocaleInfoEx(name, flags, Some(&mut buf)) };
        match text(&buf, n).and_then(|s| s.trim().parse::<u32>().ok()) {
            Some(v) if v < 7 => (v + 1) % 7,
            _ => 0,
        }
    }

    /// The locale's default calendar (`CAL_*`; Gregorian when it cannot be read).
    pub fn calendar_type(locale: Option<&str>) -> u32 {
        let name = locale.map(wide);
        let name = name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr()));
        let flags = LOCALE_ICALENDARTYPE
            | if locale.is_some() {
                LOCALE_NOUSEROVERRIDE
            } else {
                0
            };
        let mut buf = [0u16; 8];
        // SAFETY: the locale name and `buf` are live for the call; the call writes at most `buf.len()` units.
        let n = unsafe { GetLocaleInfoEx(name, flags, Some(&mut buf)) };
        text(&buf, n)
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(CAL_GREGORIAN)
    }

    /// The calendars whose years are the Gregorian ones: Gregorian itself and its US, Middle East and transliterated
    /// variants. The grid is Gregorian, so any other calendar (Buddhist, Hijri, Japanese eras...) needs another title.
    pub fn is_gregorian(calendar: u32) -> bool {
        matches!(calendar, 1 | 2 | 9..=12)
    }

    /// `picture` (or the locale's year-month format when `None`) for the date `year-month-day`. `None` when the
    /// system gives no text.
    fn date_text(
        locale: Option<&str>,
        year: i32,
        month: u32,
        day: u32,
        picture: Option<&str>,
    ) -> Option<String> {
        let t = SYSTEMTIME {
            wYear: year.clamp(1601, 9999) as u16,
            wMonth: month as u16,
            wDayOfWeek: 0,
            wDay: day as u16,
            wHour: 0,
            wMinute: 0,
            wSecond: 0,
            wMilliseconds: 0,
        };
        let name = locale.map(wide);
        let name = name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr()));
        let picture = picture.map(wide);
        let format = picture
            .as_ref()
            .map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr()));
        // With a picture the flags must be 0; the year-month format is the locale's own, so it takes the override flag.
        let flags = match (&picture, locale) {
            (Some(_), _) => 0,
            (None, Some(_)) => DATE_YEARMONTH.0 | LOCALE_NOUSEROVERRIDE,
            (None, None) => DATE_YEARMONTH.0,
        };
        let flags = ENUM_DATE_FORMATS_FLAGS(flags);
        // SAFETY: `t`, the locale name and `format` (into `picture`, which lives to the end of the function) are live
        // for the call; with no buffer the call only returns the size it needs.
        let need = unsafe { GetDateFormatEx(name, flags, Some(&t), format, None, PCWSTR::null()) };
        let mut buf = vec![0u16; usize::try_from(need).ok().filter(|n| *n > 1)?];
        // SAFETY: as above, and `buf` is live; the call writes at most `buf.len()` units.
        let n = unsafe {
            GetDateFormatEx(
                name,
                flags,
                Some(&t),
                format,
                Some(&mut buf),
                PCWSTR::null(),
            )
        };
        text(&buf, n)
    }

    /// The Gregorian name of month `month` in the locale's language (`GetCalendarInfoEx` with `CAL_GREGORIAN`, whatever
    /// the locale's own calendar is).
    fn gregorian_month_name(locale: Option<&str>, month: u32) -> Option<String> {
        let name = locale.map(wide);
        let name = name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr()));
        let caltype = CAL_SMONTHNAME1 + month.clamp(1, 12) - 1;
        // SAFETY: the locale name is live; with no buffer the call only returns the size it needs.
        let need =
            unsafe { GetCalendarInfoEx(name, CAL_GREGORIAN, PCWSTR::null(), caltype, None, None) };
        let mut buf = vec![0u16; usize::try_from(need).ok().filter(|n| *n > 1)?];
        // SAFETY: as above, and `buf` is live; the call writes at most `buf.len()` units.
        let n = unsafe {
            GetCalendarInfoEx(
                name,
                CAL_GREGORIAN,
                PCWSTR::null(),
                caltype,
                Some(&mut buf),
                None,
            )
        };
        text(&buf, n)
    }

    /// The short name of weekday `weekday` (0 = Sunday).
    pub fn weekday_name(locale: Option<&str>, weekday: u32) -> String {
        // 2023-01-01 was a Sunday; the system ignores the day of the week of a SYSTEMTIME.
        date_text(locale, 2023, 1, 1 + weekday % 7, Some("ddd")).unwrap_or_default()
    }

    /// The month and year as the locale writes them ("December 2026"). For a locale whose own calendar is not the
    /// Gregorian one (th-TH, ar-SA, fa-IR...) `DATE_YEARMONTH` would write the year of that calendar (2569 for th-TH), which does
    /// not fit the Gregorian grid under it: the title is then the Gregorian month name and year. `"12/2026"` when the
    /// system gives no text.
    pub fn month_title(locale: Option<&str>, year: i32, month: u32) -> String {
        let title = if is_gregorian(calendar_type(locale)) {
            date_text(locale, year, month, 1, None)
        } else {
            gregorian_month_name(locale, month).map(|name| format!("{name} {year}"))
        };
        title.unwrap_or_else(|| format!("{month}/{year}"))
    }
}

// --- the content --------------------------------------------------------------------------------------------------------

/// The date as the calendar reads it: today and how long until it changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Now {
    pub today: Date,
    pub ms_to_midnight: u32,
}

/// The local date now.
fn system_now() -> Now {
    let t = crate::clock::local_time();
    Now {
        today: Date {
            year: i32::from(t.wYear),
            month: u32::from(t.wMonth),
            day: u32::from(t.wDay),
        },
        ms_to_midnight: ms_until_midnight(t.wHour, t.wMinute, t.wSecond, t.wMilliseconds),
    }
}

// Slots of the window's content model: quads, images and text labels each have their own numbers.
const QUAD_HOVER: usize = 0;
const QUAD_TODAY: usize = 1;
const QUAD_PREV: usize = 2;
const QUAD_NEXT: usize = 3;
const IMAGE_PREV: usize = 0;
const IMAGE_NEXT: usize = 1;
const TEXT_TITLE: usize = 0;
const TEXT_WEEKDAY: usize = 1;
const TEXT_DAY: usize = TEXT_WEEKDAY + COLS;

pub struct Calendar {
    state: State,
    layout: Layout,
    /// Short weekday names in the order of the columns.
    names: Vec<String>,
    locale: Option<String>,
    now: fn() -> Now,
    measure: Measurer,
    /// What `measure` answered for the labels painted so far: a month has the same day numbers every paint.
    sizes: Vec<(String, TextStyle, (i32, i32))>,
    /// The title of the month shown, made again only when the month changes.
    title: Option<(Month, String)>,
    /// The glass rectangle on the screen.
    glass: Rect,
    dpi: u32,
    hc: Hc,
    hover: Option<Target>,
    pressed: Option<Target>,
    glyphs_set: bool,
}

impl Calendar {
    /// The calendar for the user's locale and the date now, under `anchor` on the monitor with work area `work`.
    pub fn new(anchor: Anchor, work: Rect, dpi: u32) -> Self {
        Self::with(anchor, work, dpi, None, system_now, measure)
    }

    /// `measure`: what sizes the labels (the tests give fixed widths).
    fn with(
        anchor: Anchor,
        work: Rect,
        dpi: u32,
        locale: Option<&str>,
        now: fn() -> Now,
        measure: Measurer,
    ) -> Self {
        let first = locale::first_weekday(locale);
        let names: Vec<String> = (0..COLS as u32)
            .map(|i| locale::weekday_name(locale, (first + i) % 7))
            .collect();
        let day_style = TextStyle::semibold(px(DAY_PX as i32, dpi).max(1) as u32);
        let weekday_style = TextStyle::regular(px(WEEKDAY_PX as i32, dpi).max(1) as u32);
        let text_w = names
            .iter()
            .map(|n| measure(n, &weekday_style).0)
            .chain([measure("00", &day_style).0])
            .max()
            .unwrap_or(0);
        let layout = Layout::new(dpi, text_w);
        let glass = place::place(
            anchor,
            (layout.w, layout.h),
            work,
            px(style::ANCHOR_GAP, dpi),
        );
        Self {
            state: State::new(now().today, first),
            layout,
            names,
            locale: locale.map(str::to_string),
            now,
            measure,
            sizes: Vec::new(),
            title: None,
            glass,
            dpi,
            hc: style::system_hc(),
            hover: None,
            pressed: None,
            glyphs_set: false,
        }
    }

    /// The button or title at a screen point; the title only counts while it has somewhere to go.
    fn target_at(&self, x: i32, y: i32) -> Option<Target> {
        let t = self
            .layout
            .target_at(x - self.glass.left, y - self.glass.top)?;
        self.usable(t).then_some(t)
    }

    fn usable(&self, t: Target) -> bool {
        t != Target::Title || self.state.can_go_today()
    }

    /// Reads the date; `true` when it changed what is shown.
    fn refresh_today(&mut self) -> bool {
        self.state.set_today((self.now)().today)
    }

    fn activate(&mut self, t: Target) -> bool {
        match t {
            Target::Prev => self.state.step(-1),
            Target::Next => self.state.step(1),
            Target::Title => self.state.go_today(),
            // A day only lights up.
            Target::Day(..) => false,
        }
    }

    /// The size of a label, measured once per text and style.
    fn size_of(&mut self, s: &str, style: &TextStyle) -> (i32, i32) {
        if let Some((_, _, size)) = self.sizes.iter().find(|(t, st, _)| t == s && st == style) {
            return *size;
        }
        let size = (self.measure)(s, style);
        self.sizes.push((s.to_string(), *style, size));
        size
    }

    fn title_text(&mut self) -> &str {
        let m = self.state.shown;
        if self.title.as_ref().is_none_or(|(shown, _)| *shown != m) {
            self.title = Some((
                m,
                locale::month_title(self.locale.as_deref(), m.year, m.month),
            ));
        }
        self.title.as_ref().map_or("", |(_, t)| t.as_str())
    }

    /// Uploads the two chevrons (once per window).
    fn set_glyphs(&mut self, win: &mut GlassWindow) {
        if self.glyphs_set {
            return;
        }
        let size = px(ICON, self.dpi).max(1) as u32;
        let mut ok = true;
        for (slot, g) in [
            (IMAGE_PREV, Glyph::ChevronLeft),
            (IMAGE_NEXT, Glyph::ChevronRight),
        ] {
            match glyph::rasterize(g, size) {
                Some(img) => {
                    if let Err(e) = win.set_image(slot, &img.rgba, size, size, Alpha::Straight) {
                        log::warn!("calendar: glyph {g:?}: {e}");
                        ok = false;
                    }
                }
                None => ok = false,
            }
        }
        self.glyphs_set = ok;
    }
}

impl Content for Calendar {
    fn max_levels(&self) -> usize {
        1
    }

    fn plan(&mut self) -> Vec<Plan> {
        vec![plan_of(self.glass, self.dpi)]
    }

    fn paint(&mut self, level: usize, win: &mut GlassWindow, glass: RectF, look: &Look) {
        if level != 0 {
            return;
        }
        let dpi = self.dpi;
        let pal = style::palette(look, &self.hc);
        let (accent, on_accent) = accent(look, &self.hc);
        let origin = [glass.x, glass.y];
        win.set_glass(0, glass, px(style::RADIUS, dpi) as f32);
        self.set_glyphs(win);

        // The plate under the hovered button, title or day (stronger while the button is down on it).
        match self.hover.filter(|t| self.usable(*t)) {
            Some(t) => win.set_quad(
                QUAD_HOVER,
                QuadSpec {
                    z: Z_PLATE,
                    rect: self.layout.rect(t).shifted(origin),
                    radius: px(style::ROW_RADIUS, dpi) as f32,
                    fill: Fill::Solid(pal.plate_of(self.pressed == Some(t))),
                    image: None,
                    opacity: 1.0,
                },
            ),
            None => win.clear_quad(QUAD_HOVER),
        }

        // The title and the buttons.
        let title_style = TextStyle::semibold(px(TITLE_PX as i32, dpi).max(1) as u32);
        let title = self.layout.rect(Target::Title);
        let title_h = self.size_of("0", &title_style).1;
        let title_origin = [
            origin[0] + title.x as f32 + px(6, dpi) as f32,
            origin[1] + title.y as f32 + (title.h - title_h) as f32 / 2.0,
        ];
        let text = self.title_text().to_string();
        put_text(
            win,
            TEXT_TITLE,
            &text,
            title_style.with_max_width(title.w.max(1) as u32),
            title_origin,
            pal.text,
        );
        let icon = px(ICON, dpi) as f32;
        for (quad, image, t) in [
            (QUAD_PREV, IMAGE_PREV, Target::Prev),
            (QUAD_NEXT, IMAGE_NEXT, Target::Next),
        ] {
            let c = self.layout.rect(t).centre();
            let rect = RectF {
                x: origin[0] + c[0] - icon / 2.0,
                y: origin[1] + c[1] - icon / 2.0,
                w: icon,
                h: icon,
            };
            win.set_quad(
                quad,
                QuadSpec {
                    z: Z_ICON,
                    rect,
                    radius: 0.0,
                    fill: Fill::Solid(pal.text),
                    image: Some(image),
                    opacity: 1.0,
                },
            );
        }

        // The weekday names.
        let weekday_style = TextStyle::regular(px(WEEKDAY_PX as i32, dpi).max(1) as u32)
            .with_max_width(self.layout.col_w.max(1) as u32);
        for col in 0..self.names.len() {
            let name = self.names[col].clone();
            let size = self.size_of(&name, &weekday_style);
            let c = self.layout.weekday(col).centre();
            put_text_centred(
                win,
                TEXT_WEEKDAY + col,
                &name,
                weekday_style,
                size,
                [origin[0] + c[0], origin[1] + c[1]],
                pal.dim,
            );
        }

        // The days: today in the accent wherever it shows (also as a neighbour's day), the other months' days dimmed.
        let day_style = TextStyle::regular(px(DAY_PX as i32, dpi).max(1) as u32);
        let today_style = TextStyle::semibold(day_style.px);
        let mut today_cell = None;
        for (row, week) in self.state.grid().iter().enumerate() {
            for (col, cell) in week.iter().enumerate() {
                let rect = self.layout.cell(row, col);
                let is_today = cell.date == self.state.today;
                if is_today {
                    today_cell = Some(rect);
                }
                let (font, ink) = match (is_today, cell.in_month) {
                    (true, _) => (today_style, on_accent),
                    (false, true) => (day_style, pal.text),
                    (false, false) => (day_style, pal.disabled),
                };
                let c = rect.centre();
                let label = cell.date.day.to_string();
                let size = self.size_of(&label, &font);
                put_text_centred(
                    win,
                    TEXT_DAY + row * COLS + col,
                    &label,
                    font,
                    size,
                    [origin[0] + c[0], origin[1] + c[1]],
                    ink,
                );
            }
        }
        match today_cell {
            Some(rect) => {
                let side = (rect.w.min(rect.h) - 2 * px(TODAY_INSET, dpi)).max(1);
                let c = rect.centre();
                let disc = RectF {
                    x: origin[0] + c[0] - side as f32 / 2.0,
                    y: origin[1] + c[1] - side as f32 / 2.0,
                    w: side as f32,
                    h: side as f32,
                };
                win.set_quad(
                    QUAD_TODAY,
                    QuadSpec {
                        z: Z_MARK,
                        rect: disc,
                        radius: side as f32 / 2.0,
                        fill: Fill::Solid(accent),
                        image: None,
                        opacity: 1.0,
                    },
                );
            }
            None => win.clear_quad(QUAD_TODAY),
        }
    }

    fn event(&mut self, event: Event) -> Reply {
        // The clock is read on every event but a pointer move: it costs a call, and a calendar left open past midnight
        // still shows the right day when the user touches it, even if the timer was late (the machine slept).
        let mut changed = !matches!(event, Event::MouseMove { .. }) && self.refresh_today();
        let mut close = false;
        match event {
            Event::MouseMove { x, y } => {
                let t = self.target_at(x, y);
                if t != self.hover {
                    self.hover = t;
                    changed = true;
                }
            }
            Event::MouseDown { x, y, primary } => {
                let before = self.pressed;
                // A day does nothing on a click: it keeps its hover plate, with no pressed colour.
                self.pressed = self
                    .target_at(x, y)
                    .filter(|t| primary && !matches!(t, Target::Day(..)));
                // The plate takes its pressed colour (or goes back to the hover one: another button went down).
                changed |= self.pressed.is_some() || before.is_some();
            }
            Event::MouseUp { x, y, primary } => {
                if let Some(pressed) = self.pressed.take() {
                    // The pressed plate goes back to the hover one, whatever the button.
                    changed = true;
                    if primary && self.target_at(x, y) == Some(pressed) {
                        changed |= self.activate(pressed);
                    }
                }
            }
            Event::CaptureLost => changed |= self.pressed.take().is_some(),
            Event::Key(vk) => match vk {
                VK_ESCAPE => close = true,
                VK_LEFT | VK_UP | VK_PRIOR => changed |= self.state.step(-1),
                VK_RIGHT | VK_DOWN | VK_NEXT => changed |= self.state.step(1),
                VK_HOME => changed |= self.state.go_today(),
                _ => {}
            },
            Event::Char('t' | 'T') => changed |= self.state.go_today(),
            Event::Char(_) | Event::Wheel { .. } => {}
            // The timer is one-shot: it is armed again for the next midnight.
            Event::Timer => {}
        }
        let timer = if event == Event::Timer {
            TimerRequest::Arm((self.now)().ms_to_midnight)
        } else {
            TimerRequest::Keep
        };
        Reply {
            redraw: changed,
            close,
            timer,
        }
    }

    fn opened(&mut self) -> TimerRequest {
        TimerRequest::Arm((self.now)().ms_to_midnight)
    }

    /// The system time or time zone changed: today may be another day, and midnight is somewhere else.
    fn time_changed(&mut self) -> Reply {
        let redraw = self.refresh_today();
        Reply {
            redraw,
            close: false,
            timer: TimerRequest::Arm((self.now)().ms_to_midnight),
        }
    }

    fn closed(&mut self, _: CloseReason) {}
}

impl Pinnable for Calendar {
    fn id(&self) -> &'static str {
        "calendar"
    }

    fn pin_rect(&self) -> IRect {
        self.layout.pin
    }
}

#[cfg(test)]
mod tests {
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
        let at =
            |c: &Calendar, r: IRect| (c.glass.left + r.x + r.w / 2, c.glass.top + r.y + r.h / 2);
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
}
