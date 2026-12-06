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
        ..Clock::default()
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

fn with_date(date_format: &str) -> Clock {
    Clock {
        date_format: date_format.into(),
        ..cfg("system", false)
    }
}

#[test]
fn the_date_follows_its_picture() {
    let gb = Locale::fixed("en-GB");
    // The default picture is what the clock has always shown.
    assert_eq!(Clock::default().date_format, "ddd d MMM");
    assert_eq!(
        format_at(&friday(), &with_date("ddd d MMM"), &gb),
        format_at(&friday(), &cfg("system", false), &gb)
    );
    assert_eq!(
        format_at(&friday(), &with_date("d MMM"), &gb),
        "4 Dec 21:42"
    );
    assert_eq!(
        format_at(&friday(), &with_date("dddd d MMMM"), &gb),
        "Friday 4 December 21:42"
    );
}

#[test]
fn none_leaves_the_time_alone() {
    let gb = Locale::fixed("en-GB");
    assert_eq!(format_at(&friday(), &with_date("none"), &gb), "21:42");
    assert_eq!(format_at(&friday(), &with_date("NONE"), &gb), "21:42");
    assert_eq!(
        format_at(&friday(), &with_date("none"), &Locale::fixed("en-US"))
            .replace(['\u{202f}', '\u{a0}'], " "),
        "9:42 PM"
    );
}

#[test]
fn a_picture_the_system_refuses_gives_the_default_date() {
    let gb = Locale::fixed("en-GB");
    // A picture with a NUL ends at it (empty here): nothing to format.
    let refused = with_date("\0");
    assert_eq!(
        format_at(&friday(), &refused, &gb),
        "Fri 4 Dec 21:42",
        "the default date"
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
            seconds: false,
            ..Clock::default()
        },
        &Locale::user()
    )
    .is_empty());
}

#[test]
fn a_picture_longer_than_63_characters_is_not_dropped() {
    // A quoted text of 90 characters: the old 64-unit buffer made the call fail and the default picture replaced it.
    let long = "x".repeat(90);
    let text =
        date_picture_text(&friday(), &format!("d'{long}'"), &Locale::fixed("en-GB")).unwrap();
    assert_eq!(text, format!("4{long}"));
    let text = time_text(
        &friday(),
        Some(&format!("H'{long}'")),
        0,
        &Locale::fixed("en-GB"),
    )
    .unwrap();
    assert_eq!(text, format!("21{long}"));
}

#[test]
fn the_size_is_asked_for_before_the_text_is_read() {
    let mut calls = Vec::new();
    let text = read_text(|buf| match buf {
        None => {
            calls.push("size");
            6 // "hello" and the NUL
        }
        Some(buf) => {
            calls.push("text");
            assert_eq!(buf.len(), 6);
            buf[..5].copy_from_slice(&"hello".encode_utf16().collect::<Vec<u16>>());
            6
        }
    });
    assert_eq!(text.as_deref(), Some("hello"));
    assert_eq!(calls, ["size", "text"]);
    // A size of 0 is the system refusing the picture; 1 is an empty text: both are none.
    assert_eq!(read_text(|_| 0), None);
    assert_eq!(read_text(|_| 1), None);
}
