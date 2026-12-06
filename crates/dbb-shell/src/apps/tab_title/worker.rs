//! The worker thread: every UIA call of the watcher happens here, never on the UI thread (one search is about 18 ms and
//! a hung browser would block it for much longer). It starts on the first need, then parks on a channel: no polling.
//!
//! The UI thread sends [`Msg::Watch`] and [`Msg::Stop`]; the UIA handlers (on UIA's own threads) send [`Msg::Signal`].
//! A signal opens a short window ([`Coalescer`]), then the shown document is read once; a title that differs from the
//! last one is queued for the UI thread, which gets [`WM_APP_TAB_TITLE`].

use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use super::plan::{Coalescer, COALESCE, MAX_TITLE_CHARS, MIN_GAP};
use super::uia::{Notify, Session};
use super::WM_APP_TAB_TITLE;
use crate::apps::Hwnd;

/// What the worker is told.
#[derive(Clone, Copy, Debug)]
pub(super) enum Msg {
    /// Watch this window (the one watched so far is let go).
    Watch(Hwnd),
    /// Watch nothing: the handlers are removed.
    Stop,
    /// A UIA event of watch number `n` (an event of an older watch is ignored).
    Signal(u64),
    /// The shell ends.
    Quit,
}

/// Titles read and not yet taken by the UI thread: (window, title). An empty title says "no tab title".
static READY: Mutex<Vec<(Hwnd, String)>> = Mutex::new(Vec::new());

fn ready() -> std::sync::MutexGuard<'static, Vec<(Hwnd, String)>> {
    READY.lock().unwrap_or_else(|e| e.into_inner())
}

/// Takes what the worker read.
pub(super) fn take_ready() -> Vec<(Hwnd, String)> {
    std::mem::take(&mut *ready())
}

fn publish(hwnd: Hwnd, title: String) {
    let first = {
        let mut r = ready();
        r.push((hwnd, title));
        r.len() == 1
    };
    if first {
        crate::msgs::post(WM_APP_TAB_TITLE, 0, 0);
    }
}

/// The handle of the worker thread, held by the UI side.
pub(super) struct Worker {
    tx: Sender<Msg>,
}

impl Worker {
    /// Starts the thread; `None` when it cannot be made.
    pub(super) fn start() -> Option<Worker> {
        let (tx, rx) = mpsc::channel();
        let own = tx.clone();
        let spawned = std::thread::Builder::new()
            .name("dbb-tab-title".into())
            .spawn(move || {
                if std::panic::catch_unwind(|| run(rx, own)).is_err() {
                    log::error!("tab title worker panicked");
                }
            });
        match spawned {
            Ok(_) => Some(Worker { tx }),
            Err(e) => {
                log::warn!("tab title worker: {e}");
                None
            }
        }
    }

    /// `false` when the worker is gone (it panicked): the caller makes a new one at its next need.
    pub(super) fn send(&self, msg: Msg) -> bool {
        self.tx.send(msg).is_ok()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // The thread ends after what it is doing; nothing waits for it (a hung browser must not hold the shell's exit).
        let _ = self.tx.send(Msg::Quit);
    }
}

/// The watch in progress.
struct Watch {
    hwnd: Hwnd,
    /// The last title published (empty: none); `None` before the first read.
    last: Option<String>,
}

fn run(rx: mpsc::Receiver<Msg>, own: Sender<Msg>) {
    // SAFETY: balanced below; UIA client calls and handlers want the multithreaded apartment.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let mut st = State {
        session: None,
        watch: None,
        number: 0,
        co: Coalescer::new(COALESCE, MIN_GAP),
    };
    loop {
        let now = Instant::now();
        let msg = match st.co.wait(now) {
            None => match rx.recv() {
                Ok(m) => m,
                Err(_) => break,
            },
            Some(wait) => match rx.recv_timeout(wait) {
                Ok(m) => m,
                Err(RecvTimeoutError::Timeout) => {
                    if st.co.is_due(Instant::now()) {
                        st.read();
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            },
        };
        match msg {
            Msg::Watch(h) => st.start(h, &own),
            Msg::Stop => st.stop(),
            Msg::Signal(n) if n == st.number && st.watch.is_some() => st.co.signal(Instant::now()),
            Msg::Signal(_) => {}
            Msg::Quit => break,
        }
    }
    st.stop();
    if com {
        // SAFETY: pairs with the successful `CoInitializeEx` above.
        unsafe { CoUninitialize() };
    }
}

struct State {
    /// Made at the start of a watch and dropped at its end: while parked, no UIA client object exists.
    session: Option<Session>,
    watch: Option<Watch>,
    /// The number of the current watch; the handlers carry it.
    number: u64,
    co: Coalescer,
}

impl State {
    fn start(&mut self, hwnd: Hwnd, own: &Sender<Msg>) {
        self.stop();
        self.number += 1;
        let session = match Session::new() {
            Ok(s) => s,
            Err(e) => {
                log::debug!("tab title: UI Automation is not available: {e}");
                publish(hwnd, String::new());
                return;
            }
        };
        let n = self.number;
        let tx = own.clone();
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

    fn stop(&mut self) {
        if let Some(session) = self.session.take() {
            session.unsubscribe();
        }
        self.watch = None;
        self.co.reset();
    }

    /// Reads the shown tab's title and publishes it when it differs from the last one. A window without a document, or a
    /// UIA error, publishes an empty title (the bar shows the app name only); it is not tried again until the next signal
    /// or front change.
    fn read(&mut self) {
        let (Some(session), Some(watch)) = (&self.session, &mut self.watch) else {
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
            publish(watch.hwnd, text);
        }
        self.co.read_done(Instant::now());
    }
}
