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
mod tests {
    use super::*;

    fn rect(w: i32, h: i32) -> Rect {
        Rect {
            left: 100,
            top: 50,
            right: 100 + w,
            bottom: 50 + h,
        }
    }

    #[test]
    fn a_window_grows_to_whole_buckets_at_its_top_left() {
        assert_eq!(bucket(1), BUCKET);
        assert_eq!(bucket(BUCKET), BUCKET);
        assert_eq!(bucket(BUCKET + 1), 2 * BUCKET);
        assert_eq!(bucket(0), BUCKET, "never an empty window");
        let b = bucketed(rect(250, 301));
        assert_eq!(
            (b.left, b.top),
            (100, 50),
            "the glass and its film stay where they are"
        );
        assert_eq!(size_of(b), (256, 384));
        assert_eq!(bucketed(b), b, "a bucketed window is its own bucket");
    }

    #[test]
    fn sizes_inside_one_bucket_are_one_size() {
        // The menus of the shell are 200 to 250 px wide and 100 to 400 high: two buckets cover them.
        let sizes: Vec<_> = [(190, 130), (250, 250), (231, 301), (200, 380)]
            .iter()
            .map(|&(w, h)| size_of(bucketed(rect(w, h))))
            .collect();
        assert_eq!(sizes, vec![(256, 256), (256, 256), (256, 384), (256, 384)]);
    }

    fn pool_of(entries: &[(u32, (i32, i32), Option<&str>)], t0: Instant) -> Pool<u32> {
        let mut pool = Pool::new();
        for &(v, size, device) in entries {
            assert!(pool
                .park(v, size, device.map(str::to_string), t0)
                .is_empty());
        }
        pool
    }

    #[test]
    fn a_level_gets_the_window_of_its_bucket_from_its_own_monitor_first() {
        let t0 = Instant::now();
        let mut pool = pool_of(
            &[
                (1, (256, 384), Some("A")),
                (2, (256, 384), Some("B")),
                (3, (256, 256), Some("B")),
            ],
            t0,
        );
        assert_eq!(
            pool.take(&[(256, 384)], Some("B")),
            vec![Some(2)],
            "same bucket, same monitor"
        );
        assert_eq!(
            pool.take(&[(256, 384)], Some("B")),
            vec![Some(1)],
            "same bucket, the other monitor: still no new size"
        );
        assert_eq!(pool.len(), 1);
        assert_eq!(pool.take(&[(256, 256)], None), vec![Some(3)]);
        assert!(pool.is_empty());
    }

    #[test]
    fn every_level_gets_its_exact_window_before_any_level_takes_a_window_of_another_size() {
        let t0 = Instant::now();
        // Level 0 would take (256, 384) as the nearest if it were served first; level 1 needs exactly that one.
        let mut pool = pool_of(&[(1, (256, 384), None), (2, (384, 384), None)], t0);
        assert_eq!(
            pool.take(&[(256, 256), (256, 384)], None),
            vec![Some(2), Some(1)]
        );
    }

    #[test]
    fn a_window_is_given_out_once_and_a_level_without_one_gets_none() {
        let t0 = Instant::now();
        let mut pool = pool_of(&[(1, (256, 256), None)], t0);
        assert_eq!(
            pool.take(&[(256, 256), (256, 256), (512, 512)], None),
            vec![Some(1), None, None]
        );
        assert!(pool.take(&[(256, 256)], None) == vec![None]);
    }

    #[test]
    fn a_window_a_little_larger_does_as_well_and_the_smallest_such_is_taken() {
        assert!(fits((256, 384), (256, 256)));
        assert!(fits((256, 256), (256, 256)));
        assert!(!fits((256, 256), (256, 384)), "too small");
        assert!(
            !fits((256, 512), (256, 256)),
            "more than a bucket larger: a menu does not sit in a calendar's window"
        );
        assert!(
            !fits((384, 256), (256, 384)),
            "larger in one direction, smaller in the other"
        );
        let t0 = Instant::now();
        let mut pool = pool_of(
            &[
                (1, (384, 384), None),
                (2, (256, 384), None),
                (3, (512, 512), None),
            ],
            t0,
        );
        assert_eq!(
            pool.take(&[(256, 256)], None),
            vec![Some(2)],
            "(256, 384) is the smallest that fits; (384, 384) fits too"
        );
        assert_eq!(pool.take(&[(256, 256)], None), vec![Some(1)]);
        assert_eq!(
            pool.take(&[(256, 256)], None),
            vec![Some(3)],
            "nothing fits: the nearest, which will change size"
        );
    }

    #[test]
    fn a_window_that_fits_does_not_shrink_while_it_is_open() {
        assert_eq!(window_size((256, 256), (0, 0)), (256, 256), "no floor");
        assert_eq!(
            window_size((256, 256), (256, 384)),
            (256, 384),
            "the submenu is smaller: the window stays"
        );
        assert_eq!(
            window_size((384, 256), (256, 384)),
            (384, 384),
            "a bigger one grows it in that direction only"
        );
    }

    #[test]
    fn the_nearest_size_is_the_fallback() {
        let t0 = Instant::now();
        let mut pool = pool_of(&[(1, (128, 128), None), (2, (512, 640), None)], t0);
        assert_eq!(
            pool.take(&[(256, 512)], None),
            vec![Some(2)],
            "nothing fits; (512, 640) is 384 away, (128, 128) is 512"
        );
    }

    #[test]
    fn a_window_is_released_after_the_minute_and_not_before() {
        let t0 = Instant::now();
        let mut pool = Pool::new();
        pool.park(1, (256, 256), None, t0);
        pool.park(2, (256, 256), None, t0 + Duration::from_secs(30));
        assert_eq!(pool.deadline(), Some(t0 + KEEP));
        assert!(pool
            .expire(t0 + KEEP - Duration::from_millis(100))
            .is_empty());
        assert_eq!(
            pool.expire(t0 + KEEP - Duration::from_millis(1)),
            vec![1],
            "a timer that rounds down still releases"
        );
        assert_eq!(pool.deadline(), Some(t0 + Duration::from_secs(30) + KEEP));
        assert_eq!(pool.expire(t0 + Duration::from_secs(30) + KEEP), vec![2]);
        assert_eq!(pool.deadline(), None, "an empty pool owes no timer");
    }

    #[test]
    fn only_so_many_windows_wait_and_the_oldest_go_first() {
        let t0 = Instant::now();
        let mut pool = Pool::new();
        let mut released = Vec::new();
        for i in 0..(MAX_PARKED as u32 + 2) {
            released.extend(pool.park(i, (256, 256), None, t0 + Duration::from_secs(u64::from(i))));
        }
        assert_eq!(pool.len(), MAX_PARKED);
        assert_eq!(released, vec![0, 1]);
        assert_eq!(pool.drain().len(), MAX_PARKED);
        assert!(pool.is_empty());
    }

    /// A popup window that counts the sources it made and the ones that ended, as `GlassWindow::refraction_stats` does.
    struct Fake {
        source: bool,
        shown: bool,
        stopped: std::rc::Rc<std::cell::Cell<u32>>,
        ready: bool,
    }

    impl Fake {
        fn new(
            source: bool,
            shown: bool,
            started: &std::rc::Rc<std::cell::Cell<u32>>,
            stopped: &std::rc::Rc<std::cell::Cell<u32>>,
        ) -> Self {
            if source {
                started.set(started.get() + 1);
            }
            Self {
                source,
                shown,
                stopped: stopped.clone(),
                ready: false,
            }
        }
    }

    impl Parkable for Fake {
        fn hide(&mut self) {
            self.shown = false;
        }
        fn holds_source(&self) -> bool {
            self.source
        }
        fn make_ready(&mut self) {
            assert!(!self.shown, "hidden before it waits");
            self.ready = true;
        }
        fn size(&self) -> (i32, i32) {
            (256, 256)
        }
        fn ids(&self) -> [isize; 2] {
            [1, 2]
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            // The window's drop stops its source.
            if self.source {
                self.stopped.set(self.stopped.get() + 1);
            }
        }
    }

    #[test]
    fn a_popup_that_closes_stops_every_source_or_parks_it_in_the_pool() {
        use std::{cell::Cell, rc::Rc};
        let (started, stopped) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        // A cascade of four: the root (shown, source), a submenu shown then hidden (a suspended source), one that was never
        // shown, and one made for a level that never opened.
        let windows = vec![
            Fake::new(true, true, &started, &stopped),
            Fake::new(true, false, &started, &stopped),
            Fake::new(false, false, &started, &stopped),
            Fake::new(false, false, &started, &stopped),
        ];
        let shown = [true, false, false, false];
        let closed = close_windows(windows, &|i| shown[i]);
        assert_eq!(
            (closed.keep.len(), closed.dropped.len()),
            (2, 2),
            "every window is parked or dropped, none lost"
        );
        assert!(
            closed
                .keep
                .iter()
                .all(|(w, _)| w.ready && w.source && !w.shown),
            "what waits is hidden and ready"
        );
        assert_eq!(
            closed.ids.len(),
            8,
            "the handles of every window, for the queued messages"
        );
        assert_eq!(
            stopped.get(),
            0,
            "parked sources are not stopped: that is the point"
        );
        // The pool then ends them: after its release every source made was stopped.
        let mut pool = Pool::new();
        let t0 = Instant::now();
        for (w, size) in closed.keep {
            assert!(pool.park(w, size, None, t0).is_empty());
        }
        drop(closed.dropped);
        assert_eq!(stopped.get(), 0, "windows without a source stop nothing");
        drop(pool.expire(t0 + KEEP));
        assert_eq!((started.get(), stopped.get()), (2, 2), "every source ended");
        // And a popup whose windows are taken again and closed again makes no source of its own.
        let mut pool = Pool::new();
        pool.park(
            Fake::new(true, false, &started, &stopped),
            (256, 256),
            None,
            t0,
        );
        for _ in 0..10 {
            let taken = pool.take(&[(256, 256)], None);
            let closed = close_windows(taken.into_iter().flatten().collect(), &|_| true);
            for (w, size) in closed.keep {
                pool.park(w, size, None, t0);
            }
        }
        assert_eq!(started.get(), 3, "ten opens, one source");
        pool.drain();
        assert_eq!((started.get(), stopped.get()), (3, 3));
    }

    #[test]
    fn the_windows_are_hidden_before_the_content_is_told_it_closed() {
        use std::{cell::RefCell, rc::Rc};
        struct Logged(Rc<RefCell<Vec<&'static str>>>);
        impl Parkable for Logged {
            fn hide(&mut self) {
                self.0.borrow_mut().push("hide");
            }
            fn holds_source(&self) -> bool {
                true
            }
            fn make_ready(&mut self) {
                self.0.borrow_mut().push("ready");
            }
            fn size(&self) -> (i32, i32) {
                (256, 256)
            }
            fn ids(&self) -> [isize; 2] {
                [1, 2]
            }
        }
        let log = Rc::new(RefCell::new(Vec::new()));
        let windows = vec![Logged(log.clone()), Logged(log.clone())];
        let closed = close_and_report(windows, &|_| true, |ids| {
            assert_eq!(ids.len(), 4);
            log.borrow_mut().push("closed");
        });
        assert_eq!(
            *log.borrow(),
            ["hide", "ready", "hide", "ready", "closed"],
            "every window is off the screen first, the report is last"
        );
        assert_eq!(closed.keep.len(), 2);
    }

    /// Capture sessions a run of `opens` menus needs. A session is made when a window is made (its first show), when a
    /// parked window is shown at another size, and when a window changes size while it is open (a submenu of another
    /// size). The same sequence of menus for both policies. `pooled`: the window sizes are bucketed and the windows
    /// pooled (the host as it is now); otherwise every open makes its windows, each the size of its glass and film (the
    /// host before).
    fn menus(opens: u32, pooled: bool) -> u32 {
        // The menus the shell makes: a root of three kinds and submenus of five, at widths and heights that cross bucket
        // edges on purpose. (glass width, glass height) plus the film of 12 px on every side.
        const ROOTS: [(i32, i32); 3] = [(214, 322), (214, 262), (230, 410)];
        const SUBS: [(i32, i32); 5] = [(180, 120), (206, 188), (250, 288), (214, 96), (222, 330)];
        let film = |(w, h): (i32, i32)| (w + 24, h + 24);
        let key = |s: (i32, i32)| {
            if pooled {
                size_of(bucketed(rect(s.0, s.1)))
            } else {
                s
            }
        };
        let mut seed = 0x2545_f491_u64;
        let mut next = move |n: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 33) as usize) % n
        };
        let t0 = Instant::now();
        let mut sessions = 0u32;
        let mut pool: Pool<(i32, i32)> = Pool::new();
        for open in 0..opens {
            let now = t0 + Duration::from_secs(u64::from(open) * 5);
            // Levels: the root and up to two submenus hovered one after the other (each level's window may change size).
            let levels = 1 + next(3);
            let mut wanted = vec![key(film(ROOTS[next(ROOTS.len())]))];
            let mut hovers: Vec<Vec<(i32, i32)>> = vec![Vec::new()];
            for _ in 1..levels {
                // The same level shows two or three different submenus while the pointer moves over the rows.
                let shown: Vec<_> = (0..1 + next(3))
                    .map(|_| key(film(SUBS[next(SUBS.len())])))
                    .collect();
                wanted.push(shown[0]);
                hovers.push(shown);
            }
            let taken = if pooled {
                pool.take(&wanted, None)
            } else {
                wanted.iter().map(|_| None).collect()
            };
            let mut held = Vec::new();
            for (got, want) in taken.into_iter().zip(&wanted) {
                match got {
                    // A window that fits keeps its size.
                    Some(have) if fits(have, *want) => held.push(have),
                    // Another size: one new session, the device stays.
                    Some(_) => {
                        sessions += 1;
                        held.push(*want);
                    }
                    // A new window.
                    None => {
                        sessions += 1;
                        held.push(*want);
                    }
                }
            }
            for (level, shown) in hovers.iter().enumerate() {
                for &size in shown.iter().skip(1) {
                    if pooled {
                        // Buckets, and a window never shrinks while it is open: only a bigger submenu is a new size.
                        let new = window_size(size, held[level]);
                        if new != held[level] {
                            sessions += 1;
                            held[level] = new;
                        }
                    } else if held[level] != size {
                        sessions += 1;
                        held[level] = size;
                    }
                }
            }
            if pooled {
                for size in held {
                    pool.park(size, size, None, now);
                }
            }
        }
        sessions
    }

    #[test]
    fn fifty_menus_need_far_fewer_capture_sessions_with_buckets_and_a_pool() {
        let before = menus(50, false);
        let after = menus(50, true);
        eprintln!("capture sessions over 50 menu opens: before {before}, after {after}");
        assert!(
            after * 4 < before,
            "{after} sessions with the pool, {before} without"
        );
    }
}
