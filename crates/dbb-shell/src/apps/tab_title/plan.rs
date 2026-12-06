//! The pure rules of the tab title watcher: when it runs, which document is the shown tab, when the worker reads again.

use std::time::{Duration, Instant};

use crate::apps::Hwnd;

/// After the first signal of a burst the worker waits this long before it reads (a tab switch raises several UIA events
/// within a few milliseconds; one read follows the last of them).
pub(super) const COALESCE: Duration = Duration::from_millis(60);
/// Two reads are at least this far apart: a shell-layer signal that keeps coming (the handlers already drop page noise,
/// see [`is_name_signal`]) costs at most one read per gap. A read is one cross-process search under the web contents host
/// (the search from the window root measured about 18 ms; the narrower one is not measured separately).
pub(super) const MIN_GAP: Duration = Duration::from_millis(200);
/// UI Automation gives up connecting to a browser that does not answer after this long (a hung one).
pub(super) const CONNECTION_TIMEOUT_MS: u32 = 1000;
/// UI Automation gives up on one call to a browser after this long.
pub(super) const TRANSACTION_TIMEOUT_MS: u32 = 2000;
/// Longest title kept, in characters (the bar truncates with an ellipsis long before this).
pub(super) const MAX_TITLE_CHARS: usize = 512;

/// What the watcher does after the front windows changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Keep,
    Stop,
    Start(Hwnd),
}

/// The window to watch: the foreground one when it is a front browser window, else the first front browser window.
pub(super) fn pick_target(browsers: &[Hwnd], foreground: Hwnd) -> Option<Hwnd> {
    browsers
        .iter()
        .copied()
        .find(|h| *h == foreground)
        .or_else(|| browsers.first().copied())
}

/// What to do now: the watcher runs only while `top_bar.window_title` is on and a front window of a browser that hides
/// its tab title is there; `watching` is the window it watches now.
pub(super) fn plan(
    enabled: bool,
    browsers: &[Hwnd],
    foreground: Hwnd,
    watching: Option<Hwnd>,
) -> Step {
    let target = if enabled {
        pick_target(browsers, foreground)
    } else {
        None
    };
    match (target, watching) {
        (None, None) => Step::Keep,
        (None, Some(_)) => Step::Stop,
        (Some(t), Some(w)) if t == w => Step::Keep,
        (Some(t), _) => Step::Start(t),
    }
}

/// `StructureChangeType_ChildAdded` (UIA's value; the handler compares the raw number).
pub(super) const CHILD_ADDED: i32 = 0;

/// Whether a `Name` change raises the worker: only Arc's WinUI layer (`TextBlock`, `ScrollViewer`) changes names when
/// the tab does. The page's own elements (a clock, a counter) change names all the time and must not cost a search.
/// `class` is the cached `ClassName` of the event's sender.
pub(super) fn is_name_signal(class: &str) -> bool {
    matches!(class, "TextBlock" | "ScrollViewer")
}

/// Whether a structure change raises the worker: a tab switch adds the new tab's content under the web contents host
/// (`ChildAdded` from `WindowlessContentsControlAutomationPeer`); removals, reorders and the page's own changes are noise.
pub(super) fn is_structure_signal(change: i32, class: &str) -> bool {
    change == CHILD_ADDED && class == "WindowlessContentsControlAutomationPeer"
}

/// The title the bar shows for a front window: the tab title when the watcher has one for it, else the window's own.
pub fn title_for_bar<'a>(window_title: &'a str, tab: Option<&'a str>) -> &'a str {
    tab.unwrap_or(window_title)
}

/// A screen rectangle (UIA's bounding rectangles and the client rect).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Bounds {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Bounds {
    fn area(self) -> i64 {
        (self.right - self.left).max(0) as i64 * (self.bottom - self.top).max(0) as i64
    }

    fn visible_in(self, client: Bounds) -> i64 {
        Bounds {
            left: self.left.max(client.left),
            top: self.top.max(client.top),
            right: self.right.min(client.right),
            bottom: self.bottom.min(client.bottom),
        }
        .area()
    }
}

/// What the shown-tab rule needs of one `Document`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct DocFacts {
    pub offscreen: bool,
    pub bounds: Bounds,
}

/// The shown tab's document: not offscreen, the largest area inside the window's client rect. Arc keeps documents of
/// hidden tabs in its tree. `None` when no document is on screen.
pub(super) fn shown_document(docs: &[DocFacts], client: Bounds) -> Option<usize> {
    docs.iter()
        .enumerate()
        .map(|(i, d)| (i, d.bounds.visible_in(client)))
        .zip(docs)
        .filter(|((_, visible), d)| !d.offscreen && *visible > 0)
        .max_by_key(|((_, visible), _)| *visible)
        .map(|((i, _), _)| i)
}

/// When the worker reads after UIA signals. Pure: the caller passes the clock.
#[derive(Debug)]
pub(super) struct Coalescer {
    window: Duration,
    gap: Duration,
    due: Option<Instant>,
    last_read: Option<Instant>,
}

impl Coalescer {
    pub(super) fn new(window: Duration, gap: Duration) -> Coalescer {
        Coalescer {
            window,
            gap,
            due: None,
            last_read: None,
        }
    }

    /// A signal came. The first one of a burst fixes the time of the read: `window` later, and not sooner than `gap`
    /// after the last read; the ones that follow before it are covered by that read.
    pub(super) fn signal(&mut self, now: Instant) {
        if self.due.is_some() {
            return;
        }
        let by_window = now + self.window;
        self.due = Some(match self.last_read {
            Some(t) => by_window.max(t + self.gap),
            None => by_window,
        });
    }

    /// How long to wait for the read; `None` when no signal is waiting.
    pub(super) fn wait(&self, now: Instant) -> Option<Duration> {
        self.due.map(|d| d.saturating_duration_since(now))
    }

    /// Whether the read is due now. When it is, the caller reads and then calls [`Coalescer::read_done`].
    pub(super) fn is_due(&self, now: Instant) -> bool {
        self.due.is_some_and(|d| d <= now)
    }

    /// A read was made (also the one at the start of a watch): nothing waits, and the gap counts from `now`.
    pub(super) fn read_done(&mut self, now: Instant) {
        self.due = None;
        self.last_read = Some(now);
    }

    /// Nothing is watched any more.
    pub(super) fn reset(&mut self) {
        self.due = None;
        self.last_read = None;
    }
}
