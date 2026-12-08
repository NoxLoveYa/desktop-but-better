//! What keeps a capture session alive (docs/shell-design.md 5.3): every `CreateCaptureSession` leaves about 0.56 MB of GPU
//! memory inside Windows that nothing gives back (`dbb_win::backdrop::mirror`), so a session is only made when it has to be.
//!
//! * **Size.** A session has the size of the region, the window grown by `grow` on every side. A blur or appearance change
//!   moves the margin the glass needs; a session that is already larger keeps serving it (the extra margin is never drawn).
//!   [`choose_grow`] grows only when the need exceeds the session (in [`GROW_BUCKET`] steps, with headroom, so a slider
//!   dragged upward crosses few of them) and shrinks only when the need is far smaller (under half the area) and has been
//!   the same for [`SHRINK_AFTER`].
//! * **Parking.** `glass.mode` leaving refraction suspends a bar's source and keeps it for [`PARK_FOR`] instead of ending
//!   it (the one minute the popup pool and the capture devices already wait); coming back inside the minute resumes the
//!   session. After it, the source ends in the background like any other. Popups are pooled by the popup host, not here.

use std::time::{Duration, Instant};

use dbb_glass::SchemeState;
use dbb_win::{
    backdrop::{BackdropSource, Region, ThumbnailMirror},
    monitor::MonitorInfo,
};

use super::SLACK;
use crate::glass_window::GlassWindow;

/// The growth of a session is a multiple of this many pixels.
pub(super) const GROW_BUCKET: u32 = 32;
/// A need far below the session must hold this long before the session is made smaller.
pub(super) const SHRINK_AFTER: Duration = Duration::from_secs(10);
/// A parked bar source waits this long for refraction to come back.
pub(super) const PARK_FOR: Duration = Duration::from_secs(60);

/// `needed` rounded up to a multiple of [`GROW_BUCKET`] (0 stays 0): the growth a session starts with.
pub(super) fn bucket_grow(needed: u32) -> u32 {
    needed.div_ceil(GROW_BUCKET) * GROW_BUCKET
}

/// The growth a session that was too small gets: half as much again, so the next steps of a slider still fit.
fn regrow(needed: u32) -> u32 {
    bucket_grow(needed.saturating_add(needed / 2))
}

/// The pixels of a region for a window of `window` grown by `grow`.
fn area(window: [u32; 2], grow: u32) -> u64 {
    (u64::from(window[0]) + 2 * u64::from(grow)) * (u64::from(window[1]) + 2 * u64::from(grow))
}

/// A need far below the session, and since when it has been the same bucket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Smaller {
    pub target: u32,
    pub since: Instant,
}

impl Smaller {
    /// When the session may be made smaller.
    pub fn due_at(&self) -> Instant {
        self.since + SHRINK_AFTER
    }
}

/// The growth to use and what is pending toward a shrink.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Grow {
    pub grow: u32,
    pub smaller: Option<Smaller>,
}

/// The growth of the session for a need of `needed` px, given the `held` growth of the running session, the `window` size
/// and what was pending (`smaller`). `grow` differing from `held` is a new session.
pub(super) fn choose_grow(
    held: u32,
    needed: u32,
    window: [u32; 2],
    smaller: Option<Smaller>,
    now: Instant,
) -> Grow {
    let keep = |smaller| Grow {
        grow: held,
        smaller,
    };
    if needed > held {
        return Grow {
            grow: regrow(needed),
            smaller: None,
        };
    }
    let target = bucket_grow(needed);
    if target >= held || area(window, target) * 2 >= area(window, held) {
        return keep(None);
    }
    match smaller {
        Some(s) if s.target == target && now + SLACK >= s.due_at() => Grow {
            grow: target,
            smaller: None,
        },
        Some(s) if s.target == target => keep(Some(s)),
        _ => keep(Some(Smaller { target, since: now })),
    }
}

/// Whether a source that the machine stops is parked instead: the setting left refraction, on a bar's window, with a
/// source to keep. Every other stop (a failure, no glass, the environment, a lost device, a monitor change) is for real.
pub(super) fn should_park(setting: bool, popup: bool, has_source: bool) -> bool {
    !setting && !popup && has_source
}

/// A suspended source of a bar, kept for the next time refraction is wanted.
pub(super) struct Parked {
    pub(super) source: ThumbnailMirror,
    /// The monitor it was made for (as `source_monitor_for` cut it).
    pub(super) monitor: MonitorInfo,
    pub(super) region: Region,
    pub(super) grow: u32,
    pub(super) since: Instant,
}

impl Parked {
    pub fn deadline(&self) -> Instant {
        self.since + PARK_FOR
    }

    pub(super) fn due(&self, now: Instant) -> bool {
        now + SLACK >= self.deadline()
    }
}

/// A parked source serves the start that wants `wanted` as its monitor.
pub(super) fn parked_fits(parked: MonitorInfo, wanted: Option<MonitorInfo>) -> bool {
    wanted == Some(parked)
}

impl GlassWindow {
    /// The growth of the region now: the need of the pieces, held to the running session's growth ([`choose_grow`]).
    pub(super) fn session_grow(&mut self, now: Instant) -> u32 {
        let needed = self.grow_now();
        let window = [
            self.rect.width().max(1) as u32,
            self.rect.height().max(1) as u32,
        ];
        let c = choose_grow(
            self.refraction.grow,
            needed,
            window,
            self.refraction.smaller,
            now,
        );
        if c.smaller.is_some() && self.refraction.smaller.is_none() {
            // A deadline now waits: the app arms its timer when it hears of it.
            crate::msgs::post_backdrop();
        }
        self.refraction.smaller = c.smaller;
        c.grow
    }

    /// A capture session was made (`why`: 0 a new source, 1 a new size): counted for the trace of the next live run.
    pub(super) fn note_session(&mut self, why: u32) {
        self.refraction.stats.sessions += 1;
        crate::trace::count("sessions", why);
        if self.refraction.popup {
            crate::trace::launcher::session(self.hwnd());
        }
    }

    /// The machine stopped the source: parked when the setting left refraction ([`should_park`]), ended otherwise.
    pub(super) fn stop_or_park(&mut self, now: Instant) {
        let has = self.refraction.source.is_some();
        if should_park(self.refraction.setting, self.refraction.popup, has) {
            self.park_source(now);
        } else {
            self.stop_source();
        }
    }

    fn park_source(&mut self, now: Instant) {
        let (Some(monitor), Some(region)) =
            (self.refraction.source_monitor, self.refraction.region)
        else {
            self.stop_source();
            return;
        };
        log::info!(
            "refraction {:#x}: source parked for {} s: {}",
            self.hwnd(),
            PARK_FOR.as_secs(),
            self.describe_source()
        );
        let Some(mut source) = self.refraction.source.take() else {
            self.stop_source();
            return;
        };
        self.release_parked();
        source.suspend();
        self.refraction.parked = Some(Parked {
            source,
            monitor,
            region,
            grow: self.refraction.grow,
            since: now,
        });
        self.refraction.stats.parked += 1;
        self.forget_source_state();
        crate::msgs::post_backdrop();
    }

    /// A start finds the parked source of the right monitor: it resumes instead of a new session. `false`: none fits (a
    /// parked one that does not is ended), the caller makes a new source.
    pub(super) fn adopt_parked(&mut self, now: Instant) -> bool {
        let wanted = self.source_monitor_for();
        let Some(parked) = self.refraction.parked.take() else {
            return false;
        };
        if !parked_fits(parked.monitor, wanted) {
            self.refraction.parked = Some(parked);
            self.release_parked();
            return false;
        }
        log::info!("refraction {:#x}: the parked source resumes", self.hwnd());
        self.refraction.source = Some(parked.source);
        self.refraction.source_monitor = Some(parked.monitor);
        self.refraction.region = Some(parked.region);
        self.refraction.grow = parked.grow;
        self.refraction.smaller = None;
        self.refraction.scheme = SchemeState::new(self.app_look.scheme);
        self.refraction.stats.reused += 1;
        self.resume_source(now);
        true
    }

    /// Ends the parked source, if any, for real (on a thread of its own).
    pub(super) fn release_parked(&mut self) {
        if let Some(parked) = self.refraction.parked.take() {
            log::info!("refraction {:#x}: the parked source ends", self.hwnd());
            let mut source = parked.source;
            super::super::stop_threads::track(source.stop_in_background());
            self.refraction.stats.stopped += 1;
        }
    }

    /// The parked source's time is up.
    pub(super) fn expire_parked(&mut self, now: Instant) {
        if self.refraction.parked.as_ref().is_some_and(|p| p.due(now)) {
            self.release_parked();
        }
    }
}
