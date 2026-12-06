//! The state the media worker publishes, the commands the UI sends, and the small pure rules around them (text
//! tidying, the clock of "playing since", the base time of a timeline read, which call a play/pause click makes).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use super::cover::Cover;

/// `PlaybackStatus` of a session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Closed,
    Opened,
    Changing,
    Stopped,
    Playing,
    Paused,
}

impl Status {
    /// From the raw value of `GlobalSystemMediaTransportControlsSessionPlaybackStatus`; an unknown value is `Closed`.
    pub(super) fn from_raw(raw: i32) -> Self {
        match raw {
            1 => Self::Opened,
            2 => Self::Changing,
            3 => Self::Stopped,
            4 => Self::Playing,
            5 => Self::Paused,
            _ => Self::Closed,
        }
    }
}

/// The controls an app enables, as a bit set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Controls(u16);

impl Controls {
    pub const NONE: Controls = Controls(0);
    pub const PLAY: Controls = Controls(1);
    pub const PAUSE: Controls = Controls(1 << 1);
    /// `IsPlayPauseToggleEnabled`.
    pub const TOGGLE: Controls = Controls(1 << 2);
    pub const PREVIOUS: Controls = Controls(1 << 3);
    pub const NEXT: Controls = Controls(1 << 4);
    /// `IsPlaybackPositionEnabled`: the app takes a seek.
    pub const SEEK: Controls = Controls(1 << 5);
    pub const SHUFFLE: Controls = Controls(1 << 6);
    pub const REPEAT: Controls = Controls(1 << 7);

    /// `true` when every bit of `other` is set.
    pub fn contains(self, other: Controls) -> bool {
        self.0 & other.0 == other.0
    }
}

impl std::ops::BitOr for Controls {
    type Output = Controls;
    fn bitor(self, rhs: Controls) -> Controls {
        Controls(self.0 | rhs.0)
    }
}

/// `AutoRepeatMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repeat {
    None,
    /// The whole list.
    List,
    /// The current track.
    Track,
}

impl Repeat {
    /// The next mode of the repeat button: none, list, track, none.
    pub fn next(self) -> Repeat {
        match self {
            Repeat::None => Repeat::List,
            Repeat::List => Repeat::Track,
            Repeat::Track => Repeat::None,
        }
    }
}

/// What the UI can ask of one session.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    PlayPause,
    Previous,
    Next,
    /// The position in 100 ns ticks; the worker clamps it to the session's seek range.
    Seek(i64),
    Shuffle(bool),
    Repeat(Repeat),
}

/// The call a play/pause click makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PlayPause {
    Toggle,
    Pause,
    Play,
}

/// `TryTogglePlayPauseAsync` when the app enables the toggle, else `TryPauseAsync` while Playing and `TryPlayAsync`
/// otherwise.
pub(super) fn play_pause_call(controls: Controls, status: Status) -> PlayPause {
    if controls.contains(Controls::TOGGLE) {
        PlayPause::Toggle
    } else if status == Status::Playing {
        PlayPause::Pause
    } else {
        PlayPause::Play
    }
}

/// The timeline of a session, in 100 ns ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timeline {
    pub start: i64,
    pub end: i64,
    /// Current as of `base_utc`.
    pub position: i64,
    pub min_seek: i64,
    pub max_seek: i64,
    /// FILETIME ticks (100 ns since 1601, UTC) of the moment `position` is true; see [`base_time`].
    pub base_utc: i64,
}

impl Timeline {
    /// A seek position inside `[min_seek, max_seek]` (`min_seek` when the range is empty or reversed).
    pub fn clamp_seek(&self, ticks: i64) -> i64 {
        ticks.clamp(self.min_seek, self.max_seek.max(self.min_seek))
    }
}

/// One media session (one publishing app, or one browser profile).
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    /// Ours, given on first sight; stays while the session lives.
    pub id: u64,
    /// `SourceAppUserModelId`, tidied.
    pub aumid: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub status: Status,
    pub controls: Controls,
    /// `None`: the app does not say.
    pub shuffle: Option<bool>,
    pub repeat: Option<Repeat>,
    /// `PlaybackRate`, 1.0 when absent.
    pub rate: f64,
    /// [`now_ms`] of the last transition into Playing.
    pub playing_since: Option<u64>,
    /// [`now_ms`] of the last transition out of Playing.
    pub last_played: Option<u64>,
    pub cover: Option<Arc<Cover>>,
    /// Only while the timeline is wanted and this is the shown session.
    pub timeline: Option<Timeline>,
}

impl Session {
    pub(super) fn new(id: u64, aumid: String) -> Self {
        Self {
            id,
            aumid,
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            status: Status::Closed,
            controls: Controls::NONE,
            shuffle: None,
            repeat: None,
            rate: 1.0,
            playing_since: None,
            last_played: None,
            cover: None,
            timeline: None,
        }
    }
}

/// What the top bar and the popover show.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// The manager answered. `false`: hide everything.
    pub available: bool,
    /// In GSMTC's order; sessions in status Closed are left out.
    pub sessions: Vec<Session>,
    /// The id of `GetCurrentSession`, when it is one of `sessions`.
    pub system_current: Option<u64>,
}

impl State {
    pub fn session(&self, id: u64) -> Option<&Session> {
        self.sessions.iter().find(|s| s.id == id)
    }
}

/// Puts `next` into `slot`. `true` when it differs, which is when the UI is told.
pub(super) fn replace_if_changed(slot: &mut State, next: State) -> bool {
    if *slot == next {
        return false;
    }
    *slot = next;
    true
}

/// The clock of [`Session::playing_since`] and [`Session::last_played`]: milliseconds since the first call, **strictly
/// increasing** (two calls never give the same value), so two sessions that start playing in one millisecond still have
/// an order, and a pick the UI stamps with it is older than every later start.
pub fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    static LAST: AtomicU64 = AtomicU64::new(0);
    let ms = START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1;
    strictly_after(&LAST, ms)
}

/// `ms`, or one more than the last value given when that is not smaller.
pub(super) fn strictly_after(last: &AtomicU64, ms: u64) -> u64 {
    let mut seen = last.load(Ordering::SeqCst);
    loop {
        let next = ms.max(seen + 1);
        match last.compare_exchange_weak(seen, next, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return next,
            Err(now) => seen = now,
        }
    }
}

/// Sets the status and stamps a transition into or out of Playing with `stamp()` (called only then).
pub(super) fn track_status(session: &mut Session, status: Status, stamp: impl FnOnce() -> u64) {
    let (was, is) = (session.status == Status::Playing, status == Status::Playing);
    if is && !was {
        session.playing_since = Some(stamp());
    } else if was && !is {
        session.last_played = Some(stamp());
    }
    session.status = status;
}

/// The longest text taken from another process (titles, artists, albums, AUMIDs), in characters.
pub(super) const TEXT_MAX: usize = 512;

/// Text from another process made safe to show: control characters and runs of blanks become one space, the ends are
/// trimmed, at most `max` characters stay.
pub(super) fn tidy(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut gap = false;
    for c in text.chars() {
        if c.is_control() || c.is_whitespace() {
            gap = !out.is_empty();
            continue;
        }
        if count == max {
            break;
        }
        if gap {
            if count + 1 == max {
                break;
            }
            out.push(' ');
            count += 1;
            gap = false;
        }
        out.push(c);
        count += 1;
    }
    out
}

/// A read of the timeline is true as of `LastUpdatedTime`. For a read made because of a change event, a time that is 0,
/// in the future, or more than 2 s older than the event's arrival is not believed (some players update the position
/// and not the time): the arrival time stands in. For a read made when the popover opens, the time is used as it is.
/// All values are FILETIME ticks.
pub(super) fn base_time(last_updated: i64, arrived: i64, from_event: bool) -> i64 {
    const STALE: i64 = 2 * 10_000_000;
    if !from_event {
        return last_updated;
    }
    if last_updated <= 0 || last_updated > arrived || arrived - last_updated > STALE {
        arrived
    } else {
        last_updated
    }
}

#[cfg(test)]
mod tests;
