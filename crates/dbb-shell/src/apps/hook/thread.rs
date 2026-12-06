//! The hook thread: the WinEvent hooks of every window of the desktop, off the UI thread.
//!
//! The system calls an out-of-context hook once per event on the thread that made it, and the events of the window
//! ranges (`DESTROY..HIDE`, `CLOAKED..UNCLOAKED`) come from every object of every process: a tooltip, a menu or a child
//! window of any app is one. Here they wake a thread of their own, which filters (a window object, a top-level window
//! or one the tracker already knows) and posts only the survivors to the UI thread, so the UI thread wakes for the
//! windows it can track.

use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    System::Threading::GetCurrentThreadId,
    UI::{
        Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
        WindowsAndMessaging::{
            DispatchMessageW, GetMessageW, PeekMessageW, PostThreadMessageW, TranslateMessage, MSG,
            PM_NOREMOVE, WM_APP, WM_QUIT,
        },
    },
};

use super::{
    is_top_level, with_shared, SharedState, EVENT_OBJECT_CLOAKED, EVENT_OBJECT_DESTROY,
    EVENT_OBJECT_HIDE, EVENT_OBJECT_UNCLOAKED, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
    EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND, OBJID_WINDOW, SHARED,
    WINEVENT_OUTOFCONTEXT,
};

/// The event ranges the hook thread listens to. `EVENT_OBJECT_NAMECHANGE` is not here: see
/// [`Tracker::sync_name_hooks`](super::Tracker).
const RANGES: [(u32, u32); 5] = [
    (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
    (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND),
    (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
    (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
    (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
];

/// The thread that owns the hooks. [`HookThread::stop`] (or the drop) unhooks and joins it.
pub(super) struct HookThread {
    thread_id: u32,
    join: Option<JoinHandle<()>>,
}

impl HookThread {
    /// Starts the thread and waits until its hooks are in; the error when they cannot be made.
    pub(super) fn start(shared: SharedState) -> Result<HookThread, String> {
        let (ready_tx, ready_rx) = mpsc::channel();
        let join = thread::Builder::new()
            .name("window-hooks".into())
            .spawn(move || run(shared, ready_tx))
            .map_err(|e| format!("window hook thread: {e}"))?;
        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(HookThread {
                thread_id,
                join: Some(join),
            }),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => Err("the window hook thread ended early".into()),
        }
    }

    /// Ends the thread (it unhooks on its way out) and waits for it.
    pub(super) fn stop(&mut self) {
        if let Some(join) = self.join.take() {
            // SAFETY: a plain call with values only; it fails when the thread is gone, which the join then confirms.
            let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
            let _ = join.join();
        }
    }
}

impl Drop for HookThread {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run(shared: SharedState, ready: mpsc::Sender<Result<u32, String>>) {
    SHARED.with(|s| *s.borrow_mut() = shared);
    // A thread has no message queue until it asks for a message: `stop` posts `WM_QUIT` to it.
    let mut msg = MSG::default();
    // SAFETY: `msg` is a live local the call writes into.
    let _ = unsafe { PeekMessageW(&mut msg, None, WM_APP, WM_APP, PM_NOREMOVE) };
    let hooks = install();
    if hooks.is_empty() {
        let _ = ready.send(Err("SetWinEventHook failed".into()));
        return;
    }
    // SAFETY: no preconditions.
    let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));
    // `GetMessageW` returns 0 on `WM_QUIT` and -1 on error: both end the loop.
    // SAFETY: `msg` is a live local the call writes into.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        // SAFETY: `msg` was filled by `GetMessageW`.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    for hook in hooks {
        // SAFETY: the handle came from `SetWinEventHook` on this thread.
        let _ = unsafe { UnhookWinEvent(hook) };
    }
}

/// All the hooks, or none (an empty list) when one cannot be made.
fn install() -> Vec<HWINEVENTHOOK> {
    let mut hooks = Vec::with_capacity(RANGES.len());
    for (lo, hi) in RANGES {
        // SAFETY: `on_hook_event` has the `WINEVENTPROC` signature and only touches this thread's `SHARED`; an
        // out-of-context hook runs it from this thread's message loop.
        let hook = unsafe {
            SetWinEventHook(
                lo,
                hi,
                None,
                Some(on_hook_event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        if hook.0.is_null() {
            for made in hooks {
                // SAFETY: the handle came from `SetWinEventHook` on this thread.
                let _ = unsafe { UnhookWinEvent(made) };
            }
            return Vec::new();
        }
        hooks.push(hook);
    }
    hooks
}

unsafe extern "system" fn on_hook_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    h: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    crate::trace::count("winevent", event);
    if id_object != OBJID_WINDOW || id_child != 0 || h.0.is_null() {
        return;
    }
    // A destroyed window has no parent any more: its `Destroy` is judged by whether it was known.
    let top_level = event != EVENT_OBJECT_DESTROY && is_top_level(h.0 as isize);
    if with_shared(|s| s.hear(event, h.0 as isize, top_level)) {
        crate::trace::count("winevent-window", event);
    }
}

/// Whether the tracker is told of a window event (`known`: the window is one the tracker was told of before).
///
/// An event of a top-level window or of a known window: a window that was hidden or cloaked because it is being
/// destroyed has no parent any more, and the tracker has to hear it to drop the window. `Destroy` comes only for a known
/// window (the callback runs after the window is gone, so a top-level window cannot be told from a child one: the
/// children, tooltips and menus of every app are the bulk of them). The system events (foreground, move, minimise)
/// always pass: they are few.
pub(super) fn hears(event: u32, top_level: bool, known: bool) -> bool {
    match event {
        EVENT_SYSTEM_FOREGROUND
        | EVENT_SYSTEM_MOVESIZEEND
        | EVENT_SYSTEM_MINIMIZESTART
        | EVENT_SYSTEM_MINIMIZEEND => true,
        EVENT_OBJECT_DESTROY => known,
        _ => top_level || known,
    }
}
