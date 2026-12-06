//! What Windows knows about the user's locale. `locale` `None` is the user's own (with their overrides);
//! `Some("en-GB")` is that locale as the system has it, for tests.

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::SYSTEMTIME,
        Globalization::{
            GetCalendarInfoEx, GetDateFormatEx, GetLocaleInfoEx, CAL_GREGORIAN, CAL_SMONTHNAME1,
            DATE_YEARMONTH, ENUM_DATE_FORMATS_FLAGS, LOCALE_ICALENDARTYPE, LOCALE_IFIRSTDAYOFWEEK,
            LOCALE_NOUSEROVERRIDE,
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
