use dbb_win::media::Timeline;

use super::*;
use crate::media::timeline::{
    clock_text, fraction, has_length, remaining_text, shown_position, tick_delay_ms, TICKS_PER_SEC,
};

const SEC: i64 = TICKS_PER_SEC;
/// The base time of the timelines below (FILETIME ticks).
const BASE: i64 = 132_000_000_000_000_000;

fn timeline(length_s: i64, position: i64) -> Timeline {
    Timeline {
        start: 0,
        end: length_s * SEC,
        position,
        min_seek: 0,
        max_seek: length_s * SEC,
        base_utc: BASE,
    }
}

#[test]
fn the_position_moves_with_the_clock_while_playing() {
    let t = timeline(200, 10 * SEC);
    let at = |status, rate, secs: i64| shown_position(&t, status, rate, BASE + secs * SEC);
    assert_eq!(at(Status::Playing, 1.0, 3), 13 * SEC);
    assert_eq!(at(Status::Playing, 2.0, 3), 16 * SEC, "at double rate");
    assert_eq!(at(Status::Playing, 0.5, 4), 12 * SEC);
    assert_eq!(at(Status::Paused, 1.0, 3), 10 * SEC, "paused: as published");
    assert_eq!(at(Status::Stopped, 1.0, 3), 10 * SEC);
    assert_eq!(at(Status::Playing, 0.0, 3), 10 * SEC, "no rate, no move");
    assert_eq!(
        at(Status::Playing, 1.0, -5),
        10 * SEC,
        "a clock before the base"
    );
}

#[test]
fn the_position_stays_inside_the_track() {
    let t = timeline(200, 10 * SEC);
    assert_eq!(
        shown_position(&t, Status::Playing, 1.0, BASE + 500 * SEC),
        200 * SEC,
        "it stops at the end"
    );
    let late = Timeline {
        start: 5 * SEC,
        position: 2 * SEC,
        ..t
    };
    assert_eq!(
        shown_position(&late, Status::Paused, 1.0, BASE),
        5 * SEC,
        "a published position before the start is clamped"
    );
    let live = Timeline {
        end: 0,
        start: 0,
        ..t
    };
    assert!(!has_length(&live));
    assert_eq!(
        shown_position(&live, Status::Playing, 1.0, BASE + 3 * SEC),
        13 * SEC,
        "no length: not clamped"
    );
}

#[test]
fn the_fill_is_a_fraction_of_the_length() {
    let t = timeline(200, 0);
    assert_eq!(fraction(&t, 0), 0.0);
    assert_eq!(fraction(&t, 50 * SEC), 0.25);
    assert_eq!(fraction(&t, 400 * SEC), 1.0);
    assert_eq!(fraction(&t, -5), 0.0);
    let live = Timeline { end: 0, ..t };
    assert_eq!(fraction(&live, 5 * SEC), 0.0);
}

#[test]
fn a_normal_track_ticks_once_per_second() {
    // 3 minutes on a 272 px track: two pixels are 1.3 s, the second turns first.
    let t = timeline(180, 10 * SEC);
    let tick = |position: i64| {
        let t = Timeline { position, ..t };
        tick_delay_ms(&t, Status::Playing, 1.0, BASE, 272)
    };
    assert_eq!(tick(10 * SEC), Some(1000 + 15), "a whole second away");
    assert_eq!(
        tick(106 * SEC / 10),
        Some(400 + 15),
        "to the next whole second"
    );
}

#[test]
fn the_tick_is_never_faster_than_ten_a_second() {
    let t = timeline(180, 1095 * SEC / 100);
    assert_eq!(
        tick_delay_ms(&t, Status::Playing, 1.0, BASE, 272),
        Some(100 + 15),
        "50 ms to the second, floored at 100"
    );
    // A 10 s clip on 272 px: two pixels are 74 ms, floored at 100.
    let clip = timeline(10, 0);
    assert_eq!(
        tick_delay_ms(&clip, Status::Playing, 1.0, BASE, 272),
        Some(100 + 15)
    );
}

#[test]
fn the_tick_follows_two_pixels_of_a_long_track() {
    // A 3 h track on 272 px: 2 px are 79 s, so the turn of the second (1 s) is the limit.
    let long = timeline(3 * 3600, 0);
    assert_eq!(
        tick_delay_ms(&long, Status::Playing, 1.0, BASE, 272),
        Some(1000 + 15)
    );
    // A 30 s track on 272 px: 2 px are 221 ms but the second is 1000 ms away: 221 ms wins.
    let short = timeline(30, 0);
    assert_eq!(
        tick_delay_ms(&short, Status::Playing, 1.0, BASE, 272),
        Some(221 + 15)
    );
    // At double rate the same distance takes half the time; the floor still holds.
    assert_eq!(
        tick_delay_ms(&short, Status::Playing, 2.0, BASE, 272),
        Some(111 + 15)
    );
    assert_eq!(
        tick_delay_ms(&short, Status::Playing, 8.0, BASE, 272),
        Some(100 + 15)
    );
    // A narrower track moves the fill less per tick: the second is the limit.
    let narrow = timeline(300, 0);
    assert_eq!(
        tick_delay_ms(&narrow, Status::Playing, 1.0, BASE, 100),
        Some(1000 + 15)
    );
}

#[test]
fn nothing_ticks_when_nothing_moves() {
    let t = timeline(180, 10 * SEC);
    assert_eq!(tick_delay_ms(&t, Status::Paused, 1.0, BASE, 272), None);
    assert_eq!(tick_delay_ms(&t, Status::Stopped, 1.0, BASE, 272), None);
    assert_eq!(tick_delay_ms(&t, Status::Playing, 0.0, BASE, 272), None);
    let live = Timeline { end: 0, ..t };
    assert_eq!(tick_delay_ms(&live, Status::Playing, 1.0, BASE, 272), None);
    let over = tick_delay_ms(&t, Status::Playing, 1.0, BASE + 500 * SEC, 272);
    assert_eq!(over, None, "at the end of the track");
}

#[test]
fn the_tick_follows_the_extrapolated_position() {
    // Published at 10.0 s; 0.6 s later the elapsed time is 10.6 s: 400 ms to the next second.
    let t = timeline(180, 10 * SEC);
    let now = BASE + SEC * 6 / 10;
    assert_eq!(
        tick_delay_ms(&t, Status::Playing, 1.0, now, 272),
        Some(400 + 15)
    );
}

#[test]
fn clock_text_is_minutes_and_seconds_and_hours_from_one_hour() {
    assert_eq!(clock_text(0), "0:00");
    assert_eq!(clock_text(83 * SEC), "1:23");
    assert_eq!(clock_text(83 * SEC + SEC / 2), "1:23", "whole seconds");
    assert_eq!(clock_text(59 * 60 * SEC + 59 * SEC), "59:59");
    assert_eq!(clock_text(3600 * SEC), "1:00:00");
    assert_eq!(clock_text(3725 * SEC), "1:02:05");
    assert_eq!(clock_text(-4 * SEC), "0:00");
    assert_eq!(remaining_text(10 * SEC, 100 * SEC), "\u{2212}1:30");
    assert_eq!(remaining_text(100 * SEC, 100 * SEC), "\u{2212}0:00");
    assert_eq!(remaining_text(120 * SEC, 100 * SEC), "\u{2212}0:00");
}
