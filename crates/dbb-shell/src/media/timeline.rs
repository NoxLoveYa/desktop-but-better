//! The shown position of a track and when the open popover must redraw it (`docs/media-player.md` 4.3). Pure: the clock
//! comes in as an argument.
//!
//! The worker publishes a timeline once (when the popover opens) and again on the player's own events. Between them the
//! position is **extrapolated** from its base time, so nothing ticks while the popover is closed, and the popover's one
//! timer fires only when the picture would change: at the next whole second of the elapsed time, or when the fill has
//! moved two physical pixels, whichever is first (never faster than 10 Hz).

use dbb_win::media::{Status, Timeline};

/// 100 ns ticks in a second (`TimeSpan`, FILETIME).
pub const TICKS_PER_SEC: i64 = 10_000_000;
/// Fastest tick: 10 Hz.
const MIN_TICK_MS: f64 = 100.0;
/// Added to every tick so the timer does not fire a hair before the second turns.
const MARGIN_MS: f64 = 15.0;
/// The fill moves at least this many physical pixels between two ticks.
const TICK_PX: f64 = 2.0;

/// The timeline has a length (`end > start`); live streams and players without one show no seek row.
pub fn has_length(t: &Timeline) -> bool {
    t.end > t.start
}

/// The position to show at `now_utc` (FILETIME ticks): while Playing, `position + (now - base) * rate` clamped to
/// `[start, end]`; otherwise the published position (clamped too). `rate` below or at 0 does not move it.
pub fn shown_position(t: &Timeline, status: Status, rate: f64, now_utc: i64) -> i64 {
    let mut pos = t.position;
    if status == Status::Playing && rate > 0.0 && now_utc > t.base_utc {
        let moved = (now_utc - t.base_utc) as f64 * rate;
        pos = pos.saturating_add(moved.min(i64::MAX as f64 / 2.0) as i64);
    }
    if has_length(t) {
        pos.clamp(t.start, t.end)
    } else {
        pos
    }
}

/// The fill of the seek bar, 0.0 to 1.0 (0.0 without a length).
pub fn fraction(t: &Timeline, position: i64) -> f32 {
    if !has_length(t) {
        return 0.0;
    }
    let done = position.clamp(t.start, t.end) - t.start;
    (done as f64 / (t.end - t.start) as f64) as f32
}

/// Milliseconds until the popover must draw the position again, or `None` when nothing moves: not Playing, no length,
/// no rate, or the position is at the end. `track_px`: the seek track's width in physical pixels.
pub fn tick_delay_ms(
    t: &Timeline,
    status: Status,
    rate: f64,
    now_utc: i64,
    track_px: i32,
) -> Option<u32> {
    if status != Status::Playing || rate <= 0.0 || !has_length(t) {
        return None;
    }
    let pos = shown_position(t, status, rate, now_utc);
    if pos >= t.end {
        return None;
    }
    let ticks_to_ms = |ticks: f64| ticks / rate / (TICKS_PER_SEC as f64 / 1000.0);
    let elapsed = pos - t.start;
    let to_next_second = ticks_to_ms((TICKS_PER_SEC - elapsed.rem_euclid(TICKS_PER_SEC)) as f64);
    let length = (t.end - t.start) as f64;
    let to_two_px = ticks_to_ms(TICK_PX * length / f64::from(track_px.max(1)));
    let ms = to_next_second.min(to_two_px).max(MIN_TICK_MS) + MARGIN_MS;
    Some(ms.ceil() as u32)
}

/// `m:ss`, or `h:mm:ss` from one hour, of a position or length in ticks (a negative value shows as 0:00).
pub fn clock_text(ticks: i64) -> String {
    let secs = (ticks.max(0) / TICKS_PER_SEC) as u64;
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// The time left, `−m:ss` (a true minus sign), for the right end of the seek row.
pub fn remaining_text(position: i64, end: i64) -> String {
    format!("\u{2212}{}", clock_text(end - position))
}
