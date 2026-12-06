//! What the media popover may do with a session, and the arithmetic of seeking. Pure: the clock comes in as an argument.

use dbb_win::media::{Command, Controls, Repeat, Session, Status, Timeline};

use crate::media::timeline::{has_length, TICKS_PER_SEC};

/// The step of the Left and Right keys.
pub const SEEK_STEP: i64 = 5 * TICKS_PER_SEC;
/// How long a seek the user made is shown before the player's own position takes over (a timeline event ends it
/// sooner).
pub const PENDING_MS: u64 = 2000;

/// What the monotonic and the wall clock say now: `ms` for the pending seek, `utc` (FILETIME ticks) for the position.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Clock {
    pub ms: u64,
    pub utc: i64,
}

/// A seek the user made, shown until the player says where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pending {
    pub ticks: i64,
    /// `Clock::ms` when it stops being shown.
    pub until: u64,
    /// The timeline the session had then: a different one is the player's answer.
    pub from: Timeline,
}

/// The play/pause button works: the session is live and its app enables the call a click makes (`PlayPause` of
/// `dbb_win::media`).
pub fn can_play_pause(s: &Session, live: bool) -> bool {
    live && (s.controls.contains(Controls::TOGGLE)
        || if s.status == Status::Playing {
            s.controls.contains(Controls::PAUSE)
        } else {
            s.controls.contains(Controls::PLAY)
        })
}

pub fn can_previous(s: &Session, live: bool) -> bool {
    live && s.controls.contains(Controls::PREVIOUS)
}

pub fn can_next(s: &Session, live: bool) -> bool {
    live && s.controls.contains(Controls::NEXT)
}

/// Shuffle and repeat are offered at all (absent, not dimmed, when the app does not enable them).
pub fn has_shuffle(s: &Session) -> bool {
    s.controls.contains(Controls::SHUFFLE)
}

pub fn has_repeat(s: &Session) -> bool {
    s.controls.contains(Controls::REPEAT)
}

/// The seek bar takes a click: the app takes a seek and the timeline has a length and a range to seek in.
pub fn seekable(s: &Session, live: bool) -> bool {
    live && s.controls.contains(Controls::SEEK)
        && s.timeline
            .as_ref()
            .is_some_and(|t| has_length(t) && t.max_seek > t.min_seek)
}

pub fn shuffle_command(s: &Session) -> Command {
    Command::Shuffle(!s.shuffle.unwrap_or(false))
}

/// Repeat cycles none, list, track, none.
pub fn repeat_command(s: &Session) -> Command {
    Command::Repeat(s.repeat.unwrap_or(Repeat::None).next())
}

/// The part of the track (0.0 to 1.0) under `x`; the track is `track_w` wide from `track_x` (the same pixels).
pub fn fraction_at(x: i32, track_x: i32, track_w: i32) -> f32 {
    ((x - track_x) as f32 / track_w.max(1) as f32).clamp(0.0, 1.0)
}

/// The position (ticks) at `fraction` of the timeline, inside what the player lets the user seek to.
pub fn seek_ticks(t: &Timeline, fraction: f32) -> i64 {
    let at = t.start + ((t.end - t.start) as f64 * f64::from(fraction.clamp(0.0, 1.0))) as i64;
    t.clamp_seek(at)
}

/// The texts of a row of "Other players" under the app's name: "App · Playing".
pub fn row_subtitle(app: &str, status: Status) -> String {
    match status {
        Status::Playing => format!("{app} \u{b7} Playing"),
        Status::Paused => format!("{app} \u{b7} Paused"),
        Status::Stopped => format!("{app} \u{b7} Stopped"),
        _ => app.to_string(),
    }
}
