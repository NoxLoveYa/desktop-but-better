//! The popup windows that wait for the next popup (docs/shell-design.md 5.3 "Menus and popovers"): pure rules, no window.
//!
//! # Why a pool
//!
//! Every `CreateCaptureSession` + `StartCapture` leaves about 0.56 MB of GPU memory behind inside Windows
//! (`docs/qa/m2-results.md` finding 1, `dbb_win::backdrop::mirror`), and a new window means a new mirror and a new
//! session. A popup that makes its windows when it opens and destroys them when it closes pays that for every menu. The
//! host therefore keeps the windows of a closed popup, parked exactly like a suspended bar source (hidden, the mirror
//! suspended: thumbnails dropped, hooks off, a window of one pixel, no frames), and the next popup takes them.
//!
//! # What makes a parked session fit
//!
//! * **Size buckets.** A session has the size of the source's region, which is the window plus the blur reach, and a
//!   new size needs a new session. The window of a popup is therefore made [`BUCKET`] pixels at a time (its glass and
//!   shadow film stay at the top left; the rest is transparent, click-through and takes no input), so menus and
//!   submenus of a few sizes, and a submenu that is another size while the pointer moves over the rows, mostly stay in
//!   one bucket and never need a session of their own.
//! * **Matching.** [`Pool::take`] gives a level the parked window of its bucket, from the monitor it will be on first,
//!   then of its bucket, then the smallest window that is a little larger ([`fits`]: it keeps its size, and the popup
//!   shows in its top left), then (a window that must change size costs one session, like a new window, but keeps the
//!   capture device) the nearest in size. A window that fits never shrinks while its popup is open ([`window_size`]),
//!   and goes back to the pool at the size it has.
//!
//! # How long it lives
//!
//! A parked source costs no frames, but its capture device's driver thread wakes about 72 times a second for as long as
//! the device lives (m2-results finding 1), so a pool must not live forever; and every release costs one future session
//! (0.56 MB). [`KEEP`] is the one minute the capture devices of `dbb_win::backdrop::device_pool` already wait for the
//! next mirror: menus come in bursts (a click, a pick, another menu a few seconds later), so the minute covers a burst
//! and the idle cost ends a minute after the last popup. At most [`MAX_PARKED`] windows wait (a cascade of four levels
//! and a popover); the oldest go first. The owner's one deadline timer covers the release (`Pool::deadline`): no polling.

use std::time::{Duration, Instant};

use dbb_win::backdrop::Rect;

/// The window of a popup is made this many pixels at a time, in both directions.
pub const BUCKET: i32 = 128;

/// How long a parked window waits for the next popup.
pub const KEEP: Duration = Duration::from_secs(60);

/// More windows than this are not kept (the oldest is released).
pub const MAX_PARKED: usize = 6;

/// A timer that fires this much before an entry's time is up still releases it (timers round).
const SLACK: Duration = Duration::from_millis(2);

/// `len` rounded up to a multiple of [`BUCKET`] (at least one bucket).
pub fn bucket(len: i32) -> i32 {
    (len.max(1) + BUCKET - 1) / BUCKET * BUCKET
}

/// The window rectangle of a popup whose glass and film occupy `outer`: the same top left, the size in buckets.
pub fn bucketed(outer: Rect) -> Rect {
    Rect {
        right: outer.left + bucket(outer.width()),
        bottom: outer.top + bucket(outer.height()),
        ..outer
    }
}

/// The width and height of `rect`.
pub fn size_of(rect: Rect) -> (i32, i32) {
    (rect.width(), rect.height())
}

/// A parked window of size `have` serves a popup that wants `want` as it is: it is at least as large and not more than a
/// bucket larger in either direction (a menu does not sit in a window made for a calendar). It keeps its size, so its
/// session is not touched; the transparent rest of the window takes no input and shows nothing.
pub fn fits(have: (i32, i32), want: (i32, i32)) -> bool {
    have.0 >= want.0 && have.1 >= want.1 && have.0 <= want.0 + BUCKET && have.1 <= want.1 + BUCKET
}

/// The size a level's window has when its popup wants `bucket` (see [`bucketed`]): a window that was taken as it fits
/// (`floor`, its size then) never shrinks while the popup is open, so a submenu that is smaller than the one before
/// changes nothing under the source. `(0, 0)` as the floor: no window to keep.
pub fn window_size(bucket: (i32, i32), floor: (i32, i32)) -> (i32, i32) {
    (bucket.0.max(floor.0), bucket.1.max(floor.1))
}

/// What the host asks of a window of a popup that closed.
pub trait Parkable {
    /// Takes the window off the screen (its source is suspended with it).
    fn hide(&mut self);
    /// The window has a refraction source (running or suspended): a capture session worth keeping.
    fn holds_source(&self) -> bool;
    /// Makes the window ready to wait: nothing of the popup is left on it, it is not activatable.
    fn make_ready(&mut self);
    /// The window's size now.
    fn size(&self) -> (i32, i32);
    /// The window handles (the visible window and the input window), for the messages that hiding them sent.
    fn ids(&self) -> [isize; 2];
}

/// What became of the windows of a popup that closed.
pub struct Closed<W> {
    /// The windows to park, each with its size.
    pub keep: Vec<(W, (i32, i32))>,
    /// The windows to destroy: no session to keep.
    pub dropped: Vec<W>,
    /// Every handle of every window: messages still queued for them are for a popup that is over.
    pub ids: Vec<isize>,
}

/// Hides the windows that are on screen (`shown(i)`) and sorts them: those with a source wait for the next popup, the
/// others go. Every window is in exactly one of the two.
pub fn close_windows<W: Parkable>(windows: Vec<W>, shown: &dyn Fn(usize) -> bool) -> Closed<W> {
    let mut closed = Closed {
        keep: Vec::new(),
        dropped: Vec::new(),
        ids: Vec::new(),
    };
    for (i, mut window) in windows.into_iter().enumerate() {
        closed.ids.extend(window.ids());
        if shown(i) {
            window.hide();
        }
        if window.holds_source() {
            window.make_ready();
            let size = window.size();
            closed.keep.push((window, size));
        } else {
            closed.dropped.push(window);
        }
    }
    closed
}

/// [`close_windows`], then `report` (it gets the handles of every window), and only then the sorted windows are handed back:
/// the popup is off the screen before the content hears that it closed. A content whose `closed` hands the foreground to
/// an app (its tray menu: a grant and the posts) must find no window of ours that could take it back or flash.
pub fn close_and_report<W: Parkable>(
    windows: Vec<W>,
    shown: &dyn Fn(usize) -> bool,
    report: impl FnOnce(&[isize]),
) -> Closed<W> {
    let closed = close_windows(windows, shown);
    report(&closed.ids);
    closed
}

/// One parked value and what a taker matches it on.
struct Parked<T> {
    value: T,
    size: (i32, i32),
    device: Option<String>,
    since: Instant,
}

/// The parked windows.
pub struct Pool<T> {
    parked: Vec<Parked<T>>,
}

impl<T> Default for Pool<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Pool<T> {
    pub const fn new() -> Self {
        Self { parked: Vec::new() }
    }

    pub fn len(&self) -> usize {
        self.parked.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.parked.is_empty()
    }

    /// Parks `value` (a window of `size` pixels last used on `device`) at `now`. Returns what does not fit, to be
    /// released: the oldest, when more than [`MAX_PARKED`] wait.
    pub fn park(
        &mut self,
        value: T,
        size: (i32, i32),
        device: Option<String>,
        now: Instant,
    ) -> Vec<T> {
        self.parked.push(Parked {
            value,
            size,
            device,
            since: now,
        });
        let mut over = Vec::new();
        while self.parked.len() > MAX_PARKED {
            let oldest = self
                .parked
                .iter()
                .enumerate()
                .min_by_key(|(_, p)| p.since)
                .map(|(i, _)| i)
                .unwrap_or(0);
            over.push(self.parked.remove(oldest).value);
        }
        over
    }

    /// One parked value for each of `wanted` (the size of each level's window), in order; `None` where nothing is
    /// parked any more. `device`: the monitor the popup opens on. A value is given out once.
    pub fn take(&mut self, wanted: &[(i32, i32)], device: Option<&str>) -> Vec<Option<T>> {
        let mut out: Vec<Option<T>> = wanted.iter().map(|_| None).collect();
        // The bucket and the monitor of the session, then the bucket: no new session. Every level is served from these two
        // before any level settles for a window of another size.
        for exact_device in [true, false] {
            for (slot, want) in out.iter_mut().zip(wanted) {
                if slot.is_some() {
                    continue;
                }
                let found = self.parked.iter().position(|p| {
                    p.size == *want && (!exact_device || p.device.as_deref() == device)
                });
                if let Some(at) = found {
                    *slot = Some(self.parked.remove(at).value);
                }
            }
        }
        // A window that is a little larger does as well (it keeps its size, `fits`): the smallest such, from the popup's
        // own monitor first.
        for (slot, want) in out.iter_mut().zip(wanted) {
            if slot.is_some() {
                continue;
            }
            let area = |p: &Parked<T>| i64::from(p.size.0) * i64::from(p.size.1);
            let found = (0..self.parked.len())
                .filter(|&k| fits(self.parked[k].size, *want))
                .min_by_key(|&k| {
                    (
                        self.parked[k].device.as_deref() != device,
                        area(&self.parked[k]),
                    )
                });
            if let Some(at) = found {
                *slot = Some(self.parked.remove(at).value);
            }
        }
        // What is left goes to the levels still without a window, the nearest in size first (it changes size: a new
        // session, but the capture device stays).
        for (slot, want) in out.iter_mut().zip(wanted) {
            if slot.is_some() {
                continue;
            }
            let distance = |p: &Parked<T>| (p.size.0 - want.0).abs() + (p.size.1 - want.1).abs();
            if let Some(at) = (0..self.parked.len()).min_by_key(|&k| distance(&self.parked[k])) {
                *slot = Some(self.parked.remove(at).value);
            }
        }
        out
    }

    /// The parked values, to be told something (the app's wake-up).
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.parked.iter_mut().map(|p| &mut p.value)
    }

    /// When the value that has waited longest is due for release; `None` when nothing is parked.
    pub fn deadline(&self) -> Option<Instant> {
        self.parked.iter().map(|p| p.since + KEEP).min()
    }

    /// Removes what has waited [`KEEP`] (a timer that fires a hair early counts) at `now`.
    pub fn expire(&mut self, now: Instant) -> Vec<T> {
        let mut gone = Vec::new();
        let mut at = 0;
        while at < self.parked.len() {
            if now + SLACK >= self.parked[at].since + KEEP {
                gone.push(self.parked.remove(at).value);
            } else {
                at += 1;
            }
        }
        gone
    }

    /// Removes everything.
    pub fn drain(&mut self) -> Vec<T> {
        self.parked.drain(..).map(|p| p.value).collect()
    }
}

#[cfg(test)]
mod tests;
