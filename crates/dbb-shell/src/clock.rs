//! The clock text of the top bar (docs/shell-design.md 6.4, `visual-design.md` §2): "Fri 4 Dec 21:42".
//!
//! The date is `GetDateFormatEx` with the picture `ddd d MMM` (short day name, day, short month name, all in the user's
//! locale); the time is `GetTimeFormatEx` in the user's locale: the system format without seconds unless `clock.seconds`,
//! or the picture of `clock.format` when it is not `"system"`. The window title and menus follow the same locale.
//!
//! The redraw is one-shot timer driven: [`ms_until_next_tick`] aligns it to the minute (or the second when the text
//! shows seconds), so an idle bar wakes once a minute.

use dbb_config::Clock;
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::SYSTEMTIME,
        Globalization::{
            GetDateFormatEx, GetTimeFormatEx, ENUM_DATE_FORMATS_FLAGS, TIME_FORMAT_FLAGS,
            TIME_NOSECONDS,
        },
        System::SystemInformation::GetLocalTime,
    },
};

/// The date picture: short day name, day of the month, short month name.
const DATE_PICTURE: &str = "ddd d MMM";
/// Added to the wait so the timer fires just after the boundary, not just before it.
const TICK_MARGIN_MS: u32 = 10;

/// The locale the text is made for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Locale {
    /// A NUL-terminated locale name; `None` is the user's default locale.
    name: Option<Vec<u16>>,
    /// `LOCALE_NOUSEROVERRIDE` or 0.
    flags: u32,
}

impl Locale {
    /// The user's locale, with the user's own format overrides (what the Windows clock shows).
    pub fn user() -> Self {
        Self {
            name: None,
            flags: 0,
        }
    }

    /// A named locale (`en-GB`) with the system's own data, never the user's overrides: the same text on every machine.
    #[cfg(test)]
    pub fn fixed(name: &str) -> Self {
        Self {
            name: Some(wide(name)),
            flags: windows::Win32::Globalization::LOCALE_NOUSEROVERRIDE,
        }
    }

    fn name(&self) -> PCWSTR {
        self.name
            .as_ref()
            .map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr()))
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The local time now.
pub fn local_time() -> SYSTEMTIME {
    // SAFETY: a plain call without arguments.
    unsafe { GetLocalTime() }
}

/// The clock text for `t`. A time picture the system refuses falls back to the system format.
pub fn format_at(t: &SYSTEMTIME, cfg: &Clock, locale: &Locale) -> String {
    let date = date_text(t, locale);
    let time = match cfg.format.as_str() {
        "system" | "" => system_time_text(t, cfg.seconds, locale),
        picture => time_text(t, Some(picture), 0, locale)
            .or_else(|| system_time_text(t, cfg.seconds, locale)),
    };
    match (date, time) {
        (Some(d), Some(t)) => format!("{d} {t}"),
        (Some(s), None) | (None, Some(s)) => s,
        (None, None) => String::new(),
    }
}

/// The clock text now.
pub fn now_text(cfg: &Clock, locale: &Locale) -> String {
    format_at(&local_time(), cfg, locale)
}

fn date_text(t: &SYSTEMTIME, locale: &Locale) -> Option<String> {
    let picture = wide(DATE_PICTURE);
    let mut buf = [0u16; 64];
    // SAFETY: `t`, `picture`, the locale name and `buf` are live for the call; the call writes at most `buf.len()` units.
    // With a picture the flags must be 0 (`LOCALE_NOUSEROVERRIDE` is refused: "Invalid flags"); the picture is ours, so
    // there is nothing for a user override to change but the names, which it does not touch.
    let n = unsafe {
        GetDateFormatEx(
            locale.name(),
            ENUM_DATE_FORMATS_FLAGS(0),
            Some(t),
            PCWSTR(picture.as_ptr()),
            Some(&mut buf),
            PCWSTR::null(),
        )
    };
    text(&buf, n)
}

fn system_time_text(t: &SYSTEMTIME, seconds: bool, locale: &Locale) -> Option<String> {
    let flags = if seconds { 0 } else { TIME_NOSECONDS.0 };
    time_text(t, None, flags, locale)
}

/// `picture` `None` is the locale's own format, the only case where `TIME_NOSECONDS` and `LOCALE_NOUSEROVERRIDE` are
/// allowed (with a picture the flags must be 0).
fn time_text(t: &SYSTEMTIME, picture: Option<&str>, flags: u32, locale: &Locale) -> Option<String> {
    let picture = picture.map(wide);
    let format = picture
        .as_ref()
        .map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr()));
    let flags = if picture.is_some() {
        0
    } else {
        locale.flags | flags
    };
    let mut buf = [0u16; 64];
    // SAFETY: as in `date_text`; `format` points into `picture`, which lives to the end of the function.
    let n = unsafe {
        GetTimeFormatEx(
            locale.name(),
            TIME_FORMAT_FLAGS(flags),
            Some(t),
            format,
            Some(&mut buf),
        )
    };
    text(&buf, n)
}

/// The text of a `Get*FormatEx` result: `n` units including the terminating NUL, 0 on failure.
fn text(buf: &[u16], n: i32) -> Option<String> {
    let n = usize::try_from(n).ok().filter(|n| *n > 1)?;
    Some(String::from_utf16_lossy(&buf[..(n - 1).min(buf.len())]))
}

/// The text shows seconds: `clock.seconds` for the system format, a seconds field in the picture otherwise.
pub fn shows_seconds(cfg: &Clock) -> bool {
    match cfg.format.as_str() {
        "system" | "" => cfg.seconds,
        picture => picture_has_seconds(picture),
    }
}

/// A time picture has a seconds field: an `s` or `ss` outside the single quotes that make literal text.
pub fn picture_has_seconds(picture: &str) -> bool {
    let mut quoted = false;
    for c in picture.chars() {
        match c {
            '\'' => quoted = !quoted,
            's' if !quoted => return true,
            _ => {}
        }
    }
    false
}

/// Milliseconds from `second`.`millisecond` of the current minute to just after the next minute boundary (or second
/// boundary when `per_second`). Never 0.
pub fn ms_until_next_tick(second: u16, millisecond: u16, per_second: bool) -> u32 {
    let ms = u32::from(millisecond).min(999);
    let into = if per_second {
        ms
    } else {
        u32::from(second).min(59) * 1000 + ms
    };
    let period = if per_second { 1000 } else { 60_000 };
    period - into + TICK_MARGIN_MS
}

/// [`ms_until_next_tick`] for the local time now.
pub fn ms_until_next_tick_now(cfg: &Clock) -> u32 {
    let t = local_time();
    ms_until_next_tick(t.wSecond, t.wMilliseconds, shows_seconds(cfg))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Friday 4 December 2026, 21:42:07.
    fn friday() -> SYSTEMTIME {
        SYSTEMTIME {
            wYear: 2026,
            wMonth: 12,
            wDayOfWeek: 5,
            wDay: 4,
            wHour: 21,
            wMinute: 42,
            wSecond: 7,
            wMilliseconds: 250,
        }
    }

    fn cfg(format: &str, seconds: bool) -> Clock {
        Clock {
            format: format.into(),
            seconds,
        }
    }

    /// Windows may put a narrow no-break space before AM/PM.
    fn plain(s: String) -> String {
        s.replace(['\u{202f}', '\u{a0}'], " ")
    }

    #[test]
    fn the_system_format_of_a_24_hour_locale_has_no_seconds() {
        assert_eq!(
            format_at(&friday(), &cfg("system", false), &Locale::fixed("en-GB")),
            "Fri 4 Dec 21:42"
        );
    }

    #[test]
    fn seconds_follow_the_key() {
        assert_eq!(
            format_at(&friday(), &cfg("system", true), &Locale::fixed("en-GB")),
            "Fri 4 Dec 21:42:07"
        );
    }

    #[test]
    fn a_12_hour_locale_shows_its_marker() {
        let s = plain(format_at(
            &friday(),
            &cfg("system", false),
            &Locale::fixed("en-US"),
        ));
        assert_eq!(s, "Fri 4 Dec 9:42 PM");
    }

    #[test]
    fn a_picture_replaces_the_system_time_format() {
        assert_eq!(
            format_at(&friday(), &cfg("HH:mm", false), &Locale::fixed("en-US")),
            "Fri 4 Dec 21:42"
        );
        assert_eq!(
            format_at(&friday(), &cfg("H.mm.ss", false), &Locale::fixed("en-GB")),
            "Fri 4 Dec 21.42.07"
        );
    }

    #[test]
    fn the_names_follow_the_locale() {
        let s = format_at(&friday(), &cfg("system", false), &Locale::fixed("fr-FR"));
        assert!(s.starts_with("ven. 4 déc"), "{s}");
        assert!(s.ends_with("21:42"), "{s}");
    }

    #[test]
    fn quoted_text_in_a_picture_is_kept() {
        assert_eq!(
            format_at(&friday(), &cfg("HH'h'mm", false), &Locale::fixed("en-GB")),
            "Fri 4 Dec 21h42"
        );
    }

    #[test]
    fn seconds_in_a_picture_are_found_outside_quotes_only() {
        assert!(picture_has_seconds("HH:mm:ss"));
        assert!(picture_has_seconds("h:mm s"));
        assert!(!picture_has_seconds("HH:mm"));
        assert!(!picture_has_seconds("HH 'sharp' mm"));
        assert!(!picture_has_seconds(""));
        assert!(shows_seconds(&cfg("system", true)) && !shows_seconds(&cfg("system", false)));
        assert!(shows_seconds(&cfg("HH:mm:ss", false)) && !shows_seconds(&cfg("HH:mm", true)));
    }

    #[test]
    fn the_timer_lands_just_after_the_next_boundary() {
        // 07.250 into the minute: 52.750 s to go.
        assert_eq!(ms_until_next_tick(7, 250, false), 52_750 + TICK_MARGIN_MS);
        assert_eq!(ms_until_next_tick(7, 250, true), 750 + TICK_MARGIN_MS);
        // Right on a boundary the next tick is a whole period away, never 0.
        assert_eq!(ms_until_next_tick(0, 0, false), 60_000 + TICK_MARGIN_MS);
        assert_eq!(ms_until_next_tick(59, 999, false), 1 + TICK_MARGIN_MS);
        // Leap seconds and bad input stay in range.
        assert_eq!(ms_until_next_tick(60, 1000, false), 1 + TICK_MARGIN_MS);
        assert!((1..=60_010).contains(&ms_until_next_tick(30, 500, false)));
    }

    #[test]
    fn the_text_now_is_not_empty() {
        assert!(!now_text(
            &Clock {
                format: "system".into(),
                seconds: false
            },
            &Locale::user()
        )
        .is_empty());
    }
}
