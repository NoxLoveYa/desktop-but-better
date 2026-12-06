//! The worker thread: every UIA call of the watcher happens here, never on the UI thread (one search is about 18 ms and
//! a hung browser would block it for much longer). It starts on the first need, then parks on a channel: no polling.
//!
//! The UI thread sends [`Msg::Watch`] and [`Msg::Stop`]; the UIA handlers (on UIA's own threads) send [`Msg::Signal`].
//! A signal opens a short window ([`super::plan::Coalescer`]), then the shown document is read once; a title that
//! differs from the last one is queued for the UI thread, which gets [`WM_APP_TAB_TITLE`].

mod mailbox;
mod state;

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Instant;

use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use super::uia::Session;
use super::WM_APP_TAB_TITLE;
use crate::apps::Hwnd;
use mailbox::Mailbox;
use state::{Flow, State};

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

/// A message that changes what is watched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Cmd {
    Watch(Hwnd),
    Stop,
    Quit,
}

/// What a batch of messages comes to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Folded {
    /// The last `Watch`, `Stop` or `Quit` of the batch: the ones before it are void.
    pub command: Option<Cmd>,
    /// A signal of the current watch is in the batch and no command follows or precedes it: arm the coalescer.
    pub arm: bool,
}

/// Folds the messages the worker found waiting (the one it woke for and what a drain added). Only the last command acts:
/// a watch that is replaced at once is never started. Signals only arm the coalescer: they belong to the watch before any
/// command of the batch (the new watch's handlers do not exist yet), so a command voids them; without one, those of the
/// `current` watch count (an older watch's are stale).
pub(super) fn fold(msgs: impl IntoIterator<Item = Msg>, current: u64) -> Folded {
    let mut folded = Folded::default();
    let mut signalled = false;
    for m in msgs {
        match m {
            Msg::Watch(h) => folded.command = Some(Cmd::Watch(h)),
            Msg::Stop => folded.command = Some(Cmd::Stop),
            Msg::Quit => folded.command = Some(Cmd::Quit),
            Msg::Signal(n) => signalled |= n == current,
        }
    }
    folded.arm = signalled && folded.command.is_none();
    folded
}

static MAILBOX: Mailbox = Mailbox::new();

/// Takes the titles the worker read (and re-arms the wake-up message).
pub(super) fn take_ready() -> Vec<(Hwnd, String)> {
    MAILBOX.take()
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
            .spawn(move || run(rx, own));
        match spawned {
            Ok(_) => Some(Worker { tx }),
            Err(e) => {
                log::warn!("tab title worker: {e}");
                None
            }
        }
    }

    /// `false` when the worker is gone (its thread ended, for instance on a panic of a debug build; a release build
    /// aborts): the caller makes a new one at its next need.
    pub(super) fn send(&self, msg: Msg) -> bool {
        self.tx.send(msg).is_ok()
    }

    /// A worker whose thread is not there: `send` fails, as after a panic.
    #[cfg(test)]
    pub(super) fn dead() -> Worker {
        Worker {
            tx: mpsc::channel().0,
        }
    }

    /// A worker that is only a channel, and the end of it the test reads.
    #[cfg(test)]
    pub(super) fn channel() -> (Worker, Receiver<Msg>) {
        let (tx, rx) = mpsc::channel();
        (Worker { tx }, rx)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // The thread ends after what it is doing; nothing waits for it (a hung browser must not hold the shell's exit).
        let _ = self.tx.send(Msg::Quit);
    }
}

/// Balances the thread's COM initialisation, also when the thread unwinds.
struct ComGuard(bool);

impl ComGuard {
    fn init() -> ComGuard {
        // SAFETY: balanced by `Drop`; UIA client calls and handlers want the multithreaded apartment.
        ComGuard(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: pairs with the successful `CoInitializeEx` of `init`.
            unsafe { CoUninitialize() };
        }
    }
}

fn open_session() -> Option<Session> {
    match Session::new() {
        Ok(s) => Some(s),
        Err(e) => {
            log::debug!("tab title: UI Automation is not available: {e}");
            None
        }
    }
}

fn post_wake_up() -> bool {
    crate::msgs::post(WM_APP_TAB_TITLE, 0, 0)
}

/// The next message, or `None` when the worker ends. A wait that runs out reads what is due and waits again.
fn next_message(rx: &Receiver<Msg>, st: &mut State<Session>) -> Option<Msg> {
    loop {
        match st.wait(Instant::now()) {
            None => return rx.recv().ok(),
            Some(wait) => match rx.recv_timeout(wait) {
                Ok(m) => return Some(m),
                Err(RecvTimeoutError::Timeout) => st.tick(Instant::now()),
                Err(RecvTimeoutError::Disconnected) => return None,
            },
        }
    }
}

fn run(rx: Receiver<Msg>, own: Sender<Msg>) {
    // Declared first, dropped last: the state (and its UIA objects) goes before COM does.
    let _com = ComGuard::init();
    let mut st = State::new(
        Box::new(open_session),
        Box::new(|hwnd, title| MAILBOX.publish(hwnd, title, post_wake_up)),
        own,
    );
    while let Some(first) = next_message(&rx, &mut st) {
        // A burst of events queues many messages: act once on the whole of it.
        let batch = std::iter::once(first).chain(std::iter::from_fn(|| rx.try_recv().ok()));
        if st.apply(fold(batch, st.number()), Instant::now()) == Flow::Quit {
            break;
        }
    }
}

#[cfg(test)]
mod tests;
