//! `SetWinEventHook`, out of context, on a thread of its own: window events as messages to a
//! thread that sleeps in `GetMessageW`. No timer, no polling.
//!
//! The events are the ones that can change which windows are behind a region or in front of a
//! monitor: show, hide, reorder, destroy, cloak, uncloak, minimise, foreground, move/size
//! start and end, and location change. A change of the z-order of top-level windows is
//! announced as `EVENT_OBJECT_REORDER` of the *desktop window's* client object, not as an event
//! of the window that moved (LB2 measured it), so that one is delivered with the desktop window as
//! its `hwnd`.
//!
//! A hook callback has no user-data pointer, so the handler lives in a `thread_local` of the hook
//! thread: one [`WinEventWatcher`] is one thread and owns its handler; there is no state shared
//! between watchers.

use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc,
    },
    thread::{self, JoinHandle},
};

use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    System::Threading::GetCurrentThreadId,
    UI::{
        Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
        WindowsAndMessaging::{
            DispatchMessageW, GetAncestor, GetDesktopWindow, GetMessageW, PostThreadMessageW,
            TranslateMessage, GA_PARENT, MSG, WM_APP, WM_QUIT,
        },
    },
};

use super::error::{BackdropError, Result};
use crate::clock::qpc_100ns;

/// What happened to a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The foreground window changed.
    Foreground,
    /// The user started moving or resizing a window.
    MoveSizeStart,
    /// The user stopped moving or resizing a window.
    MoveSizeEnd,
    /// A window is being minimised.
    MinimizeStart,
    /// A window was restored from minimised.
    MinimizeEnd,
    /// A window was destroyed.
    Destroy,
    /// A window was shown.
    Show,
    /// A window was hidden.
    Hide,
    /// The z-order changed (`hwnd` is the desktop window).
    Reorder,
    /// A window moved or resized.
    Location,
    /// A window was cloaked.
    Cloaked,
    /// A window was uncloaked.
    Uncloaked,
}

const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const EVENT_SYSTEM_MOVESIZESTART: u32 = 0x000A;
const EVENT_SYSTEM_MOVESIZEEND: u32 = 0x000B;
const EVENT_SYSTEM_MINIMIZESTART: u32 = 0x0016;
const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x0017;
const EVENT_OBJECT_DESTROY: u32 = 0x8001;
const EVENT_OBJECT_SHOW: u32 = 0x8002;
const EVENT_OBJECT_HIDE: u32 = 0x8003;
const EVENT_OBJECT_REORDER: u32 = 0x8004;
const EVENT_OBJECT_LOCATIONCHANGE: u32 = 0x800B;
const EVENT_OBJECT_CLOAKED: u32 = 0x8017;
const EVENT_OBJECT_UNCLOAKED: u32 = 0x8018;
const OBJID_WINDOW: i32 = 0;
const WINEVENT_OUTOFCONTEXT: u32 = 0;

impl Kind {
    fn from_event(event: u32) -> Option<Self> {
        Some(match event {
            EVENT_SYSTEM_FOREGROUND => Kind::Foreground,
            EVENT_SYSTEM_MOVESIZESTART => Kind::MoveSizeStart,
            EVENT_SYSTEM_MOVESIZEEND => Kind::MoveSizeEnd,
            EVENT_SYSTEM_MINIMIZESTART => Kind::MinimizeStart,
            EVENT_SYSTEM_MINIMIZEEND => Kind::MinimizeEnd,
            EVENT_OBJECT_DESTROY => Kind::Destroy,
            EVENT_OBJECT_SHOW => Kind::Show,
            EVENT_OBJECT_HIDE => Kind::Hide,
            EVENT_OBJECT_REORDER => Kind::Reorder,
            EVENT_OBJECT_LOCATIONCHANGE => Kind::Location,
            EVENT_OBJECT_CLOAKED => Kind::Cloaked,
            EVENT_OBJECT_UNCLOAKED => Kind::Uncloaked,
            _ => return None,
        })
    }

    /// True for events that can change which windows are behind a region, or their order.
    pub fn is_structural(self) -> bool {
        !matches!(self, Kind::Location | Kind::MoveSizeStart | Kind::MoveSizeEnd)
    }
}

/// What the hook thread hands to the handler.
#[derive(Clone, Copy, Debug)]
pub enum Event {
    /// A window event (already filtered to top-level windows).
    Window {
        /// What happened.
        kind: Kind,
        /// The window (`HWND` as an integer).
        hwnd: isize,
        /// When the hook callback was entered ([`qpc_100ns`] units), before the handler's own work:
        /// the time an animation counts from.
        at: i64,
    },
    /// A command posted with [`WinEventWatcher::post`].
    Command(usize),
}

/// How many callbacks the system made and how many reached the handler.
#[derive(Debug, Default)]
pub struct EventStats {
    /// Every callback (any object: caret, cursor, child windows).
    pub callbacks: AtomicU64,
    /// Callbacks for a top-level window that the handler saw.
    pub delivered: AtomicU64,
}

type Handler = Box<dyn FnMut(Event)>;

thread_local! {
    /// The hook callback runs on the hook thread, so its state lives here.
    static STATE: RefCell<Option<(Handler, Arc<EventStats>)>> = const { RefCell::new(None) };
}

/// True when `h` is a top-level window (its parent is the desktop).
fn is_top_level(h: HWND) -> bool {
    // SAFETY: plain calls with a handle by value; `GetAncestor` returns the desktop for a
    // top-level window (and for the desktop itself), a program's window for a child.
    unsafe { GetAncestor(h, GA_PARENT) == GetDesktopWindow() }
}

unsafe extern "system" fn on_win_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    h: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    // Before anything else (`EnumWindows`, `GetAncestor` and the handler come later): the time the
    // callback was entered is what the animations count from.
    let at = qpc_100ns();
    STATE.with(|s| {
        // The handler is already running (it pumped messages): drop the event.
        let Ok(mut s) = s.try_borrow_mut() else {
            return;
        };
        let Some((handler, stats)) = s.as_mut() else {
            return;
        };
        stats.callbacks.fetch_add(1, Ordering::Relaxed);
        // SAFETY: no preconditions.
        let desktop_reorder = event == EVENT_OBJECT_REORDER && h == unsafe { GetDesktopWindow() };
        if !desktop_reorder && (id_object != OBJID_WINDOW || id_child != 0 || h.0.is_null()) {
            return;
        }
        let Some(kind) = Kind::from_event(event) else {
            return;
        };
        // `GetAncestor` fails for a window that is gone, and an out-of-context callback runs after
        // the window was destroyed: the `Destroy` of a top-level window would never get through the
        // test. It is delivered without it (a child window's `Destroy` comes too, so the handler
        // ignores windows it does not know).
        if !desktop_reorder && kind != Kind::Destroy && !is_top_level(h) {
            return;
        }
        stats.delivered.fetch_add(1, Ordering::Relaxed);
        handler(Event::Window {
            kind,
            hwnd: h.0 as isize,
            at,
        });
    });
}

/// Message that carries a command to the hook thread (`wparam` is the command).
const WM_COMMAND_FOR_HOOK: u32 = WM_APP + 7;

/// Posts `command` to the hook thread `thread_id` (what [`WinEventWatcher::post`] does, for a
/// thread that only has the id: the animation clock). False when the thread has no message queue.
pub fn post_command(thread_id: u32, command: usize) -> bool {
    // SAFETY: a plain call with values only; it fails when the thread is gone.
    unsafe { PostThreadMessageW(thread_id, WM_COMMAND_FOR_HOOK, WPARAM(command), LPARAM(0)) }.is_ok()
}

/// Owns the hook thread. Dropping it unhooks and joins.
pub struct WinEventWatcher {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
    /// Callback counters.
    pub stats: Arc<EventStats>,
}

impl WinEventWatcher {
    /// Starts the thread, installs the hooks and calls `make_handler` on the new thread to build
    /// the handler (so it may own thread-bound state, such as DWM thumbnails). Returns when the
    /// hooks are in.
    pub fn start<H, F>(make_handler: F) -> Result<Self>
    where
        H: FnMut(Event) + 'static,
        F: FnOnce() -> Result<H> + Send + 'static,
    {
        let stats = Arc::new(EventStats::default());
        let thread_stats = stats.clone();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<u32>>();
        let thread = thread::Builder::new()
            .name("win-events".into())
            .spawn(move || hook_thread(make_handler, thread_stats, ready_tx))
            .map_err(BackdropError::Thread)?;
        let thread_id = ready_rx
            .recv()
            .map_err(|_| BackdropError::Missing("the hook thread ended early"))??;
        Ok(Self {
            thread_id,
            thread: Some(thread),
            stats,
        })
    }

    /// Sends a command to the handler, on the hook thread.
    pub fn post(&self, command: usize) {
        post_command(self.thread_id, command);
    }

    /// Unhooks and joins the thread. Safe to call twice.
    pub fn stop(&mut self) {
        if let Some(t) = self.thread.take() {
            // SAFETY: a plain call with values only.
            let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
            let _ = t.join();
        }
    }
}

impl Drop for WinEventWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

fn hook_thread<H, F>(make_handler: F, stats: Arc<EventStats>, ready: mpsc::Sender<Result<u32>>)
where
    H: FnMut(Event) + 'static,
    F: FnOnce() -> Result<H>,
{
    let handler = match make_handler() {
        Ok(h) => h,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    STATE.with(|s| *s.borrow_mut() = Some((Box::new(handler), stats)));
    let ranges = [
        (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
        (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
        (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
        (EVENT_OBJECT_DESTROY, EVENT_OBJECT_REORDER),
        (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
        (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
    ];
    let hooks: Vec<HWINEVENTHOOK> = ranges
        .iter()
        .map(|&(lo, hi)| {
            // SAFETY: `on_win_event` has the `WINEVENTPROC` signature and only touches this
            // thread's `STATE`; out-of-context hooks run it from this thread's message loop.
            unsafe {
                SetWinEventHook(lo, hi, None, Some(on_win_event), 0, 0, WINEVENT_OUTOFCONTEXT)
            }
        })
        .collect();
    let unhook = |hooks: &[HWINEVENTHOOK]| {
        for hook in hooks.iter().filter(|h| !h.0.is_null()) {
            // SAFETY: the handle came from `SetWinEventHook` on this thread.
            let _ = unsafe { UnhookWinEvent(*hook) };
        }
    };
    if hooks.iter().any(|h| h.0.is_null()) {
        unhook(&hooks);
        STATE.with(|s| *s.borrow_mut() = None);
        let _ = ready.send(Err(BackdropError::Unsupported("SetWinEventHook failed")));
        return;
    }
    // SAFETY: no preconditions.
    let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));
    let mut msg = MSG::default();
    // `GetMessageW` returns 0 on WM_QUIT and -1 on error: both end the loop.
    // SAFETY: `msg` is a live local the call writes into.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        if msg.hwnd.0.is_null() && msg.message == WM_COMMAND_FOR_HOOK {
            STATE.with(|s| {
                if let Ok(mut s) = s.try_borrow_mut() {
                    if let Some((handler, _)) = s.as_mut() {
                        handler(Event::Command(msg.wParam.0));
                    }
                }
            });
            continue;
        }
        // SAFETY: `msg` was filled by `GetMessageW`.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    unhook(&hooks);
    // Dropping the handler on this thread (it may own DWM thumbnails).
    STATE.with(|s| *s.borrow_mut() = None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_map_to_kinds() {
        assert_eq!(Kind::from_event(EVENT_OBJECT_SHOW), Some(Kind::Show));
        assert_eq!(Kind::from_event(EVENT_OBJECT_LOCATIONCHANGE), Some(Kind::Location));
        assert_eq!(Kind::from_event(EVENT_OBJECT_REORDER), Some(Kind::Reorder));
        assert_eq!(Kind::from_event(0x8005), None);
    }

    #[test]
    fn only_a_location_change_or_a_move_size_event_leaves_the_window_list_alone() {
        assert!(Kind::Reorder.is_structural());
        assert!(Kind::Show.is_structural());
        assert!(Kind::Foreground.is_structural());
        assert!(!Kind::Location.is_structural());
        assert!(!Kind::MoveSizeStart.is_structural());
        assert!(!Kind::MoveSizeEnd.is_structural());
    }

    #[test]
    fn the_hook_thread_starts_takes_a_command_and_stops() {
        let (tx, rx) = mpsc::channel();
        let mut watcher = WinEventWatcher::start(move || {
            Ok(move |event: Event| {
                if let Event::Command(c) = event {
                    let _ = tx.send(c);
                }
            })
        })
        .expect("hook thread");
        watcher.post(7);
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)), Ok(7));
        watcher.stop();
        watcher.stop();
    }

    #[test]
    fn a_handler_that_fails_to_build_is_an_error() {
        let result = WinEventWatcher::start(|| -> Result<fn(Event)> {
            Err(BackdropError::Unsupported("test"))
        });
        assert!(matches!(result, Err(BackdropError::Unsupported("test"))));
    }
}
