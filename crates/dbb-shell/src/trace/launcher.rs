//! The Start launcher's numbers under `DBB_TRACE` (`docs/start-launcher.md` 11.5 L12, checks D11 and D13): one timeline
//! per open (Win up, the UI's turn, the foreground, the first paint, the liquid hand-over, the capture sessions started,
//! each keystroke to its draw), the file query's round trip, and the list of every worker as marks. Every call is one
//! relaxed atomic load without the variable. All calls come from the UI thread; the lock is only for the `static`.

use std::sync::Mutex;
use std::time::Instant;

/// What one open has seen so far.
struct Timeline {
    began: Instant,
    /// How old the Win key's release was when the UI took the open (`None`: a click or Ctrl+Esc has no such tick).
    win_up_ms: Option<u32>,
    /// A key or character reached the panel and is not drawn yet.
    key: Option<Instant>,
    /// Capture sessions started since the open began.
    sessions: u32,
    /// The liquid hand-over was already told for this open.
    liquid: bool,
    /// The panel's own window (its first paint names it): a pinned popover's sessions are not the panel's.
    window: Option<isize>,
}

fn ms(from: Instant, now: Instant) -> f64 {
    now.saturating_duration_since(from).as_secs_f64() * 1000.0
}

impl Timeline {
    fn new(now: Instant, win_up_ms: Option<u32>) -> Self {
        Self {
            began: now,
            win_up_ms,
            key: None,
            sessions: 0,
            liquid: false,
            window: None,
        }
    }

    /// `+12.3 ms` since the open began, and the same from Win up when that is known.
    fn stamp(&self, now: Instant) -> String {
        let since = ms(self.began, now);
        match self.win_up_ms {
            Some(up) => format!(
                "+{since:.1} ms ({:.1} ms after Win up)",
                f64::from(up) + since
            ),
            None => format!("+{since:.1} ms"),
        }
    }

    fn event(&self, what: &str, now: Instant) -> String {
        format!("trace: launcher open {}: {what}", self.stamp(now))
    }

    fn input(&mut self, now: Instant) {
        self.key.get_or_insert(now);
    }

    fn drawn(&mut self, now: Instant) -> Option<String> {
        let at = self.key.take()?;
        Some(format!(
            "trace: launcher keystroke to draw {:.1} ms (event handled to paint finished)",
            ms(at, now)
        ))
    }

    /// A capture session of `window`: counted only for the panel's own window.
    fn session(&mut self, window: isize, now: Instant) -> Option<String> {
        if self.window != Some(window) {
            return None;
        }
        self.sessions += 1;
        Some(self.event(&format!("capture session {} started", self.sessions), now))
    }

    fn liquid(
        &mut self,
        window: isize,
        now: Instant,
        sessions: u64,
        reused: u64,
    ) -> Option<String> {
        if self.window != Some(window) || std::mem::replace(&mut self.liquid, true) {
            return None;
        }
        let what = format!(
            "liquid glass presented (window: {sessions} sessions made, {reused} source reuses; a session started above means a cold open)"
        );
        Some(self.event(&what, now))
    }

    fn closed(&self, now: Instant) -> String {
        format!(
            "trace: launcher panel closed after {:.1} ms; capture sessions started in its life: {}",
            ms(self.began, now),
            self.sessions
        )
    }
}

static OPEN: Mutex<Option<Timeline>> = Mutex::new(None);
/// The newest file query: its generation and when it went out.
static FILES: Mutex<Option<(u64, Instant)>> = Mutex::new(None);

/// Runs `f` on the open's timeline when tracing is on and an open is going.
fn with(f: impl FnOnce(&mut Timeline, Instant) -> Option<String>) {
    if !super::enabled() {
        return;
    }
    let Ok(mut open) = OPEN.lock() else { return };
    if let Some(line) = open.as_mut().and_then(|t| f(t, Instant::now())) {
        log::info!("{line}");
    }
}

/// An open begins on the UI's turn. `win_up_ms`: how long ago the Win key's release was (the hook's tick).
pub fn begin(win_up_ms: Option<u32>) {
    if !super::enabled() {
        return;
    }
    let now = Instant::now();
    if let Ok(mut open) = OPEN.lock() {
        *open = Some(Timeline::new(now, win_up_ms));
    }
    with(|t, now| Some(t.event("the UI took the open", now)));
}

/// A step of the open: `what` (the popup came up, the foreground result, the first paint).
pub fn event(what: &str) {
    with(|t, now| Some(t.event(what, now)));
}

/// A key or a character reached the panel (the start of "keystroke → draw").
pub fn input() {
    with(|t, now| {
        t.input(now);
        None
    });
}

/// The panel finished a paint: closes the keystroke that waited for it.
pub fn drawn() {
    with(Timeline::drawn);
}

/// The panel's window painted: it is the one window whose sessions and hand-over this open counts.
pub fn window(hwnd: isize) {
    with(|t, _| {
        t.window = Some(hwnd);
        None
    });
}

/// A capture session was made for the window `hwnd` (`GlassWindow::note_session`).
pub fn session(hwnd: isize) {
    with(|t, now| t.session(hwnd, now));
}

/// The first refraction frame of the popup window `hwnd` was presented. `sessions` and `reused`: that window's `Stats`.
pub fn liquid(hwnd: isize, sessions: u64, reused: u64) {
    with(|t, now| t.liquid(hwnd, now, sessions, reused));
}

/// The panel closed: the summary of the open.
pub fn end() {
    if !super::enabled() {
        return;
    }
    let Ok(mut open) = OPEN.lock() else { return };
    if let Some(t) = open.take() {
        log::info!("{}", t.closed(Instant::now()));
    }
}

/// A file query of `generation` went to the index worker.
pub fn files_asked(generation: u64) {
    if super::enabled() {
        if let Ok(mut f) = FILES.lock() {
            *f = Some((generation, Instant::now()));
        }
    }
}

/// An answer of `generation` was taken (the time includes the wait for the UI's turn).
pub fn files_answered(generation: u64) {
    if !super::enabled() {
        return;
    }
    let Ok(f) = FILES.lock() else { return };
    if let Some((asked, at)) = *f {
        if asked == generation {
            log::info!(
                "trace: launcher file query {generation} answered {:.1} ms after it was asked",
                ms(at, Instant::now())
            );
        }
    }
}

#[cfg(test)]
mod tests;
