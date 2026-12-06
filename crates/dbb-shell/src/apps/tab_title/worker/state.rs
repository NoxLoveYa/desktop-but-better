//! The worker's state machine, apart from the thread and the channel so that it runs without UI Automation in tests.

use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{Cmd, Folded, Msg};
use crate::apps::tab_title::plan::{Coalescer, COALESCE, MAX_TITLE_CHARS, MIN_GAP};
use crate::apps::tab_title::uia::{Notify, WatchSession};
use crate::apps::Hwnd;

/// The watch in progress.
struct Watch {
    hwnd: Hwnd,
    /// The last title published (empty: none); `None` before the first read.
    last: Option<String>,
}

/// Whether the worker loop goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Flow {
    Continue,
    Quit,
}

pub(super) struct State<S: WatchSession> {
    /// Makes a UIA client at the start of a watch (`None`: UI Automation is not available).
    open: Box<dyn FnMut() -> Option<S>>,
    /// Queues a read title for the UI thread.
    publish: Box<dyn FnMut(Hwnd, String)>,
    /// A sender of the worker's own channel, for the handlers' signals.
    own: Sender<Msg>,
    /// Made at the start of a watch and dropped at its end: while parked, no UIA client object exists.
    session: Option<S>,
    watch: Option<Watch>,
    /// The number of the current watch; the handlers carry it.
    number: u64,
    co: Coalescer,
}

impl<S: WatchSession> State<S> {
    pub(super) fn new(
        open: Box<dyn FnMut() -> Option<S>>,
        publish: Box<dyn FnMut(Hwnd, String)>,
        own: Sender<Msg>,
    ) -> State<S> {
        State {
            open,
            publish,
            own,
            session: None,
            watch: None,
            number: 0,
            co: Coalescer::new(COALESCE, MIN_GAP),
        }
    }

    /// The number of the current watch.
    pub(super) fn number(&self) -> u64 {
        self.number
    }

    /// How long to wait for a message; `None`: nothing is pending, wait for ever.
    pub(super) fn wait(&self, now: Instant) -> Option<Duration> {
        self.co.wait(now)
    }

    /// The wait ended without a message: reads when a signal's window is over.
    pub(super) fn tick(&mut self, now: Instant) {
        if self.co.is_due(now) {
            self.read();
        }
    }

    /// Acts on what a drain of the channel found (see [`super::fold`]).
    pub(super) fn apply(&mut self, folded: Folded, now: Instant) -> Flow {
        match folded.command {
            Some(Cmd::Watch(h)) => self.start(h),
            Some(Cmd::Stop) => self.stop(),
            Some(Cmd::Quit) => return Flow::Quit,
            None => {
                if folded.arm && self.watch.is_some() {
                    self.co.signal(now);
                }
            }
        }
        Flow::Continue
    }

    pub(super) fn start(&mut self, hwnd: Hwnd) {
        self.stop();
        self.number += 1;
        let Some(mut session) = (self.open)() else {
            (self.publish)(hwnd, String::new());
            return;
        };
        let n = self.number;
        let tx = self.own.clone();
        let notify: Notify = Arc::new(move || {
            let _ = tx.send(Msg::Signal(n));
        });
        if let Err(e) = session.subscribe(hwnd, &notify) {
            // The title is still read once; later changes are not heard until the next front change.
            log::debug!("tab title: no subscription on window {hwnd:#x}: {e}");
        }
        self.session = Some(session);
        self.watch = Some(Watch { hwnd, last: None });
        self.read();
    }

    pub(super) fn stop(&mut self) {
        if let Some(mut session) = self.session.take() {
            session.unsubscribe();
        }
        self.watch = None;
        self.co.reset();
    }

    /// Reads the shown tab's title and publishes it when it differs from the last one. A window without a document, or a
    /// UIA error, publishes an empty title (the bar shows the app name only); it is not tried again until the next signal
    /// or front change.
    fn read(&mut self) {
        let (Some(session), Some(watch)) = (&mut self.session, &mut self.watch) else {
            return;
        };
        let title = session.read_title(watch.hwnd);
        let text: String = title
            .as_deref()
            .unwrap_or("")
            .chars()
            .take(MAX_TITLE_CHARS)
            .collect();
        if watch.last.as_deref() != Some(text.as_str()) {
            if title.is_none() {
                log::debug!("tab title: no document in window {:#x}", watch.hwnd);
            } else {
                // The title itself is never logged.
                log::debug!(
                    "tab title of window {:#x}: {} chars",
                    watch.hwnd,
                    text.chars().count()
                );
            }
            watch.last = Some(text.clone());
            (self.publish)(watch.hwnd, text);
        }
        self.co.read_done(Instant::now());
    }
}

impl<S: WatchSession> Drop for State<S> {
    /// Removes the handlers when the thread ends (also on an unwinding panic of a debug build).
    fn drop(&mut self) {
        self.stop();
    }
}
