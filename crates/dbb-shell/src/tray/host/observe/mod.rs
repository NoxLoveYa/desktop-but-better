//! The explorer observer (docs/shell-design.md 6.5, "Icons added to explorer before or around the host", option O3).
//!
//! Our window sees only the calls that reach it. An app that added its icon to explorer before our window existed, or whose
//! re-add landed on explorer's taskbar in a z-order gap, is invisible to it. The observer watches explorer's tray from
//! inside: `dbb_trayhook.dll` (crate `dbb-trayhook`) is hooked (`WH_CALLWNDPROCRET`: after explorer handled the call, with
//! its answer) onto the thread of explorer's `Shell_TrayWnd`, copies every tray `WM_COPYDATA` explorer receives, the answer
//! and the tick it read the call at, to a message-only window of ours, and each report is applied to the model like a call
//! that reached us (without a forward and without a reply). An icon we do not hold is adopted only when explorer answered
//! non-zero.
//!
//! * `thread`: the observer's thread, its window and the hook; the report is parsed and its picture read there, while the
//!   sender waits. `hook`: the Win32 calls. `cache`: the DLL is loaded from a copy named by its content hash (`sha256`).
//! * `own` and `stamps`: our own forwards are dropped (explorer's hook sees them too, also one that timed out; a small ring
//!   of recent payloads, each consumed by the report that matches) and the two inputs are ordered by one counter. `plan`:
//!   when to install, follow explorer to a new thread, wait for a tray, or not hook at all. All three are pure and tested.
//! * `apply`: the host side, on `WM_APP_OBSERVED`.
//!
//! The hook is installed after the host's window exists and before the first `TaskbarCreated` (the `hook` step of
//! `steps::run_steps`), put on explorer's new tray thread when explorer restarts, and removed before the window is destroyed
//! and before the last broadcast. Any failure is one warning and the host runs as before. Credit: `CREDITS.md`.

mod apply;
mod cache;
mod hook;
mod own;
mod plan;
mod sha256;
mod stamps;
mod thread;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, PostThreadMessageW, WM_APP, WM_QUIT};

#[cfg(test)]
pub(super) use apply::take_batch;
pub(super) use apply::{on_observed, Observed};
pub(super) use own::push_forward;
pub(super) use stamps::{next_stamp, Stamps};

use thread::{Ready, Target, ThreadArgs};

use super::{hwnd_of, with_state, Shared, HOST_HWND};

/// Posted to the host's window when the observer queued something (coalesced: one in flight).
pub(super) const WM_APP_OBSERVED: u32 = WM_APP + 2;
/// Posted to the observer's window: explorer may have restarted, look for its tray thread again.
const WM_APP_FOLLOW: u32 = WM_APP + 1;
/// Posted to the observer's window before `WM_QUIT`: take the hook off now, while the loop still answers reports.
const WM_APP_STOP: u32 = WM_APP + 3;

/// Reports queued for the host at most; a call past that is counted and lost (the host's thread is stuck).
const QUEUE: usize = 512;
/// The thread's start and stop are waited for this long at most.
const WAIT: Duration = Duration::from_millis(3000);

/// A wake-up is in flight.
static WAKE_ARMED: AtomicBool = AtomicBool::new(false);

/// Tells the host's thread there is something queued (`WM_APP_OBSERVED`), unless that is already told.
fn wake() {
    if WAKE_ARMED.swap(true, Ordering::AcqRel) {
        return;
    }
    let ours = HOST_HWND.load(Ordering::Acquire);
    // SAFETY: a plain post; a window that is gone fails harmlessly.
    let posted = ours != 0
        && unsafe { PostMessageW(Some(hwnd_of(ours)), WM_APP_OBSERVED, WPARAM(0), LPARAM(0)) }
            .is_ok();
    if !posted {
        WAKE_ARMED.store(false, Ordering::Release);
    }
}

/// The host takes the wake-up: the next report posts another one.
fn disarm_wake() {
    WAKE_ARMED.store(false, Ordering::Release);
}

/// What the `hook` step is told (tests give a thread and the places of the DLL and its copy).
#[derive(Clone, Debug, Default)]
pub struct Config {
    pub isolated: bool,
    /// Tests: an isolated host hooks this thread.
    pub test_thread: Option<u32>,
    /// Where the DLL ships and where its copies live (`None`: next to the program, the settings folder).
    pub dll: Option<PathBuf>,
    pub cache: Option<PathBuf>,
}

/// A running observer: its thread and window.
pub struct Observer {
    window: isize,
    tid: u32,
    thread: Option<std::thread::JoinHandle<()>>,
    ended: mpsc::Receiver<()>,
}

/// Tells the starter when the thread is gone, however it ends.
struct EndedOnDrop(mpsc::Sender<()>);

impl Drop for EndedOnDrop {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

impl Observer {
    /// Starts the thread and waits for it, `wait` at most. A thread that is not up by then is **given up**: `args.cancel` is
    /// set, so it ends by itself (before it installs a hook, or removing the one it did install) and nothing is left running
    /// that nobody holds.
    fn spawn(args: ThreadArgs, wait: Duration) -> Result<Self, String> {
        let cancel = args.cancel.clone();
        let (ready_tx, ready_rx) = mpsc::channel::<Ready>();
        let (ended_tx, ended_rx) = mpsc::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("tray-observe".into())
            .spawn(move || {
                let _ended = EndedOnDrop(ended_tx);
                thread::run(args, ready_tx);
            })
            .map_err(|e| format!("thread: {e}"))?;
        match ready_rx.recv_timeout(wait) {
            Ok(Ok((window, tid))) => Ok(Self {
                window,
                tid,
                thread: Some(thread),
                ended: ended_rx,
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                // Set before the last look at the channel: a report of "up" sent after the timeout but before this is seen
                // here and ended; one sent after this finds `cancel` set (the thread checks it after it sends).
                cancel.store(true, Ordering::SeqCst);
                if let Ok(Ok((_, tid))) = ready_rx.try_recv() {
                    // SAFETY: a plain post to a thread id; a thread that is gone fails harmlessly.
                    let _ = unsafe { PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0)) };
                }
                Err("the thread did not start in time; it is told to end".to_owned())
            }
        }
    }

    /// Explorer may have restarted: the thread looks its tray window up again and hooks the new thread. Asynchronous.
    pub fn follow(&self) {
        // SAFETY: a plain post; a window that is gone fails harmlessly. Anyone may post it: it only makes the thread look.
        let _ = unsafe {
            PostMessageW(
                Some(hwnd_of(self.window)),
                WM_APP_FOLLOW,
                WPARAM(0),
                LPARAM(0),
            )
        };
    }

    /// Ends the thread: the hook is removed (`WM_APP_STOP`, handled inside the message loop), then the loop ends and the window
    /// goes. Waits for it, [`WAIT`] at most.
    pub fn stop(mut self) {
        // SAFETY: plain posts; a window or thread that is gone fails harmlessly. The two are queued in order: the hook goes
        // while the loop still reads its queue, then the loop ends.
        unsafe {
            let _ = PostMessageW(
                Some(hwnd_of(self.window)),
                WM_APP_STOP,
                WPARAM(0),
                LPARAM(0),
            );
            let _ = PostThreadMessageW(self.tid, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if matches!(
            self.ended.recv_timeout(WAIT),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) {
            log::warn!("tray observer: its thread did not end in {WAIT:?}");
            return;
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The `hook` step: starts the observer unless the plan says not to. Nothing here fails the host: a reason not to observe is
/// one log line (info for a plan that skips, warning for a failure) and the host runs as before.
pub(super) fn start(cfg: &Config, shared: &Arc<Shared>) {
    let tray_tid = if cfg.isolated {
        0
    } else {
        let ours = HOST_HWND.load(Ordering::Acquire);
        super::explorer::find_explorer_tray(ours).map_or(0, |(h, _)| hook::thread_of(h))
    };
    let elevated = !cfg.isolated && hook::self_elevated();
    let target = match plan::plan(elevated, cfg.isolated, cfg.test_thread, tray_tid) {
        plan::Plan::Skip(plan::Skip::Isolated) => return,
        plan::Plan::Skip(why) => {
            log::info!(
                "tray observer: no hook ({why}); calls that reach explorer first are not seen"
            );
            return;
        }
        plan::Plan::Install { tid } if cfg.isolated => {
            Target::Thread(Arc::new(AtomicU32::new(tid)))
        }
        plan::Plan::WaitForTray if cfg.isolated => Target::Thread(Arc::new(AtomicU32::new(0))),
        plan::Plan::Install { .. } | plan::Plan::WaitForTray => Target::Explorer,
    };
    let (tx, rx) = mpsc::sync_channel::<Observed>(QUEUE);
    disarm_wake();
    let args = ThreadArgs {
        target,
        dll: cfg.dll.clone(),
        cache: cfg.cache.clone(),
        tx,
        shared: shared.clone(),
        cancel: Arc::new(AtomicBool::new(false)),
        #[cfg(test)]
        gates: Default::default(),
    };
    match Observer::spawn(args, WAIT) {
        Ok(observer) => {
            with_state(|s| {
                s.observer = Some(observer);
                s.observed_rx = Some(rx);
            });
        }
        Err(e) => {
            log::warn!("tray observer: not started ({e}); the host runs without it, as before")
        }
    }
}

/// Tests: the receiver the next `WM_APP_TEST_OBSERVED_RX` hands to the host (a test sends to its sender, as the observer does).
#[cfg(test)]
pub(super) static TEST_RX: std::sync::Mutex<Option<mpsc::Receiver<Observed>>> =
    std::sync::Mutex::new(None);

/// Tests: the host's queue is the receiver in [`TEST_RX`].
#[cfg(test)]
pub(super) fn take_test_rx() {
    let rx = TEST_RX.lock().unwrap_or_else(|p| p.into_inner()).take();
    with_state(|s| s.observed_rx = rx);
}

/// The `unhook` step: the hook is removed and the observer's thread ended. Before the window is destroyed and before the last
/// `TaskbarCreated`.
pub(super) fn stop() {
    let observer = with_state(|s| s.observer.take()).flatten();
    if let Some(o) = observer {
        o.stop();
    }
}

/// Explorer's tray window may be a new one (`TaskbarCreated`): the hook follows. A no-op without an observer.
pub(super) fn follow() {
    with_state(|s| {
        if let Some(o) = &s.observer {
            o.follow();
        }
    });
}

#[cfg(test)]
mod tests;
