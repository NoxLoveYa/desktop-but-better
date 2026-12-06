//! The two thread bodies of a watcher: the hub's listener (`shared_thread`) and the one with hooks of its own (`hook_thread`).

use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};

use windows::Win32::{
    System::Threading::GetCurrentThreadId,
    UI::{
        Accessibility::{SetWinEventHook, HWINEVENTHOOK},
        WindowsAndMessaging::{
            DispatchMessageW, GetForegroundWindow, GetMessageW, PeekMessageW, TranslateMessage,
            MSG, PM_NOREMOVE, WM_APP,
        },
    },
};

use super::{
    follow_window, on_win_event, unhook_all, Event, EventStats, Kind, Scope, ALL_RANGES, FOLLOW,
    FOLLOW_MODE, STATE, WINEVENT_OUTOFCONTEXT, WM_COMMAND_FOR_HOOK, WM_HOOKS_FOR_HOOK, WM_RESYNC,
};
use crate::backdrop::{
    error::{BackdropError, Result},
    win_event_hub::{Control, EventHub, Intake},
};

/// The thread of a [`Scope::Shared`] watcher: no hooks, only a message loop. It is in the hub's hearing before the
/// handler is built (the first window list of a tracker), so an event between the list and the first message is
/// queued and not lost.
pub(super) fn shared_thread<H, F>(
    skip_process: Option<u32>,
    hub: Arc<EventHub>,
    make_handler: F,
    stats: Arc<EventStats>,
    quit: Arc<AtomicBool>,
    ready: mpsc::Sender<Result<(u32, Option<Control>)>>,
) where
    H: FnMut(Event) + 'static,
    F: FnOnce() -> Result<H>,
{
    // A thread has no message queue until it asks for a message: the hub posts to it from here on.
    let mut msg = MSG::default();
    // SAFETY: `msg` is a live local the call writes into.
    let _ = unsafe { PeekMessageW(&mut msg, None, WM_APP, WM_APP, PM_NOREMOVE) };
    // SAFETY: no preconditions.
    let thread_id = unsafe { GetCurrentThreadId() };
    let subscription = match hub.subscribe(thread_id, skip_process, stats.clone()) {
        Ok(s) => s,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let handler = match make_handler() {
        Ok(h) => h,
        Err(e) => {
            drop(subscription);
            let _ = ready.send(Err(e));
            return;
        }
    };
    STATE.with(|s| *s.borrow_mut() = Some((Box::new(handler), stats)));
    let intake = subscription.intake();
    let _ = ready.send(Ok((thread_id, Some(subscription.control()))));
    shared_loop(&quit, &intake);
    // Out of the hub's hearing before anything is dropped: the thread id may be reused once this thread is gone.
    drop(subscription);
    // Dropping the handler on this thread (it may own DWM thumbnails).
    STATE.with(|s| *s.borrow_mut() = None);
}

/// The message loop of a shared watcher: the hub's events, resyncs and commands go to the handler.
fn shared_loop(quit: &AtomicBool, intake: &Intake) {
    let mut msg = MSG::default();
    // SAFETY: `msg` is a live local the call writes into.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        if quit.load(Ordering::Acquire) {
            break;
        }
        if !msg.hwnd.0.is_null() {
            // SAFETY: `msg` was filled by `GetMessageW`.
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            continue;
        }
        let event = shared_event(&msg);
        // A message of the hub leaves the queue (the count the hub caps), whatever the handler does with it.
        let from_hub = matches!(event, Some(Event::Window { .. } | Event::Resync));
        let resync_due = if from_hub {
            intake.received()
        } else {
            intake.resync_due()
        };
        if let Some(event) = event {
            deliver_shared(event);
        }
        // The queue dropped events while it was full and has drained: read the windows again, once.
        if resync_due && !matches!(event, Some(Event::Resync)) {
            deliver_shared(Event::Resync);
        }
    }
}

/// The event a thread message of a shared watcher carries.
fn shared_event(msg: &MSG) -> Option<Event> {
    if msg.message == WM_COMMAND_FOR_HOOK {
        Some(Event::Command(msg.wParam.0))
    } else if msg.message == WM_RESYNC {
        Some(Event::Resync)
    } else {
        Kind::from_message(msg.message).map(|kind| Event::Window {
            kind,
            hwnd: msg.wParam.0 as isize,
            at: msg.lParam.0 as i64,
        })
    }
}

/// Hands `event` to the handler of this thread, counting a window event.
fn deliver_shared(event: Event) {
    STATE.with(|s| {
        if let Ok(mut s) = s.try_borrow_mut() {
            if let Some((handler, stats)) = s.as_mut() {
                if matches!(event, Event::Window { .. }) {
                    stats.callbacks.fetch_add(1, Ordering::Relaxed);
                    stats.delivered.fetch_add(1, Ordering::Relaxed);
                }
                handler(event);
            }
        }
    });
}

pub(super) fn hook_thread<H, F>(
    scope: Scope,
    make_handler: F,
    stats: Arc<EventStats>,
    quit: Arc<AtomicBool>,
    ready: mpsc::Sender<Result<(u32, Option<Control>)>>,
) where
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
    let all_ranges = ALL_RANGES;
    let ranges: &[(u32, u32)] = match scope {
        Scope::All => &all_ranges,
        Scope::Foreground => &all_ranges[..1],
        // Never here (a shared watcher has `shared_thread`).
        Scope::Shared { .. } => &[],
    };
    let mut hooks = install(ranges);
    if hooks.iter().any(|h| h.0.is_null()) {
        unhook(&hooks);
        STATE.with(|s| *s.borrow_mut() = None);
        let _ = ready.send(Err(BackdropError::Unsupported("SetWinEventHook failed")));
        return;
    }
    if scope == Scope::Foreground {
        FOLLOW_MODE.with(|m| m.set(true));
        // SAFETY: no preconditions.
        follow_window(unsafe { GetForegroundWindow() });
    }
    // SAFETY: no preconditions.
    let _ = ready.send(Ok((unsafe { GetCurrentThreadId() }, None)));
    hook_loop(scope, &quit, ranges, &mut hooks);
    unhook(&hooks);
    // Dropping the handler on this thread (it may own DWM thumbnails).
    STATE.with(|s| *s.borrow_mut() = None);
}

/// Hooks `ranges` for every process and thread; a hook that could not be made is null.
fn install(ranges: &[(u32, u32)]) -> Vec<HWINEVENTHOOK> {
    ranges
        .iter()
        .map(|&(lo, hi)| {
            // SAFETY: `on_win_event` has the `WINEVENTPROC` signature and only touches this
            // thread's `STATE`; out-of-context hooks run it from this thread's message loop.
            unsafe {
                SetWinEventHook(
                    lo,
                    hi,
                    None,
                    Some(on_win_event),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            }
        })
        .collect()
}

/// Takes off `hooks` and the scoped hooks of a foreground watcher.
fn unhook(hooks: &[HWINEVENTHOOK]) {
    unhook_all(hooks);
    if let Some(f) = FOLLOW.with(|f| f.borrow_mut().take()) {
        unhook_all(&f.hooks);
    }
    FOLLOW_MODE.with(|m| m.set(false));
}

/// The message loop of a hook thread: commands go to the handler, the hook switch changes `hooks`, the rest is
/// dispatched.
fn hook_loop(
    scope: Scope,
    quit: &AtomicBool,
    ranges: &[(u32, u32)],
    hooks: &mut Vec<HWINEVENTHOOK>,
) {
    let mut msg = MSG::default();
    // `GetMessageW` returns 0 on WM_QUIT and -1 on error: both end the loop.
    // SAFETY: `msg` is a live local the call writes into.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        if quit.load(Ordering::Acquire) {
            break;
        }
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
        if msg.hwnd.0.is_null() && msg.message == WM_HOOKS_FOR_HOOK {
            // A foreground-scoped watcher follows one thread and has no use for this.
            if scope == Scope::All {
                switch_hooks(ranges, hooks, msg.wParam.0);
            }
            continue;
        }
        // SAFETY: `msg` was filled by `GetMessageW`.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Takes the hooks off (`on` is 0) or puts them on again.
fn switch_hooks(ranges: &[(u32, u32)], hooks: &mut Vec<HWINEVENTHOOK>, on: usize) {
    if on == 0 {
        unhook_all(hooks);
        hooks.clear();
    } else if hooks.len() < ranges.len() {
        // Off, or only some hooks stayed after a failed install: whole set again.
        unhook_all(hooks);
        *hooks = install(ranges);
        hooks.retain(|h| !h.0.is_null());
        if hooks.len() < ranges.len() {
            // Kept short on purpose: the next `set_hooks(true)` tries again.
            log::warn!("win events: the hooks could not be put on again; window events are lost");
        }
    }
}
