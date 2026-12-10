//! The message queue of the host: held back while windows change, pumped one message at a time.

use std::cell::Cell;

use windows::Win32::{
    Foundation::HWND,
    UI::{
        Input::KeyboardAndMouse::{GetCapture, ReleaseCapture},
        WindowsAndMessaging::{
            GetForegroundWindow, IsIconic, IsWindow, IsWindowVisible, SetForegroundWindow,
        },
    },
};

use super::{
    pin::Hosts, CloseReason, Host, Msg, Outcome, Raw, HANDOVER, HANDOVER_MS, HOSTS, PUMPING, QUEUE,
};

pub(super) fn hwnd(h: isize) -> HWND {
    HWND(h as *mut _)
}

/// Runs `f` with the messages of the popup windows held back, then handles them: windows made or destroyed inside `f`
/// send messages (activation, focus, capture) that must not reach a handler while the host list is half changed.
pub(super) fn held<R>(f: impl FnOnce() -> R) -> R {
    let outer = PUMPING.replace(true);
    let result = f();
    if !outer {
        PUMPING.set(false);
        pump();
    }
    result
}

/// `window` has the mouse capture.
pub(super) fn holds_capture(window: isize) -> bool {
    // SAFETY: a plain call.
    window != 0 && unsafe { GetCapture() }.0 as isize == window
}

/// Releases the mouse capture when `window` holds it; a capture another window took is left alone.
pub(super) fn release_capture_of(window: isize) {
    if holds_capture(window) {
        // SAFETY: a plain call.
        let _ = unsafe { ReleaseCapture() };
    }
}

pub(super) fn foreground_now() -> isize {
    // SAFETY: a plain call.
    unsafe { GetForegroundWindow() }.0 as isize
}

/// The window a pinned popup took the foreground from, when `foreground` is one of its windows.
pub(super) fn pinned_previous(foreground: isize) -> Option<isize> {
    if foreground == 0 {
        return None;
    }
    HOSTS
        .try_with(|h| {
            h.try_borrow()
                .ok()?
                .pinned
                .iter()
                .find(|p| p.owns(foreground))
                .map(|p| p.previous)
                .filter(|p| *p != 0)
        })
        .ok()
        .flatten()
}

/// The window a closed popup left for the next one to return the foreground to, once.
pub(super) fn take_handover() -> Option<isize> {
    let (window, at) = HANDOVER.with(Cell::take)?;
    // SAFETY: a plain call with a handle by value; a stale handle fails.
    let alive = window != 0 && unsafe { IsWindow(Some(hwnd(window))) }.as_bool();
    (alive && at.elapsed().as_millis() < HANDOVER_MS).then_some(window)
}

/// The popup that was to open (and take over the handed-over window) will not: gives the foreground back to the window
/// the closed popup left, once. Nothing happens without a fresh handover.
pub fn return_handover() {
    if let Some(window) = take_handover() {
        restore_foreground(window);
    }
}

/// `SetForegroundWindow(window)` when it is still a window the user can be given back (alive, visible, not minimised).
pub(super) fn restore_foreground(window: isize) {
    if window == 0 {
        return;
    }
    let prev = hwnd(window);
    // SAFETY: plain calls with a handle by value; a stale handle fails.
    unsafe {
        if IsWindow(Some(prev)).as_bool()
            && IsWindowVisible(prev).as_bool()
            && !IsIconic(prev).as_bool()
        {
            let _ = SetForegroundWindow(prev);
        }
    }
}

/// An active popup is open (or being handled right now). Pinned popups do not count: the dock's auto-hide and the
/// menus ask whether something holds the foreground.
pub fn is_open() -> bool {
    // An error means the thread-local is being destroyed (the host's windows send messages while it drops): no popup.
    HOSTS
        .try_with(|h| h.try_borrow().map_or(true, |hosts| hosts.active.is_some()))
        .unwrap_or(false)
}

/// A popup is open, active or pinned (or being handled right now).
pub fn any_open() -> bool {
    HOSTS
        .try_with(|h| {
            h.try_borrow().map_or(true, |hosts| {
                hosts.active.is_some() || !hosts.pinned.is_empty()
            })
        })
        .unwrap_or(false)
}

pub(super) fn dispatch(raw: Raw) {
    dispatch_from(0, raw);
}

pub(super) fn dispatch_from(win: isize, raw: Raw) {
    // The queue is gone during thread-local destruction: the message has nobody to handle it.
    if QUEUE
        .try_with(|q| q.borrow_mut().push_back(Msg { win, raw }))
        .is_err()
    {
        return;
    }
    pump();
}

/// Handles the queued messages one at a time, outside any borrow of the hosts. Not re-entered: a message that arrives
/// while a handler runs (sent by `SetWindowPos`, `ShowWindow`...) is picked up by the loop already running.
pub(super) fn pump() {
    if PUMPING.replace(true) {
        return;
    }
    while let Some(msg) = QUEUE
        .try_with(|q| q.borrow_mut().pop_front())
        .ok()
        .flatten()
    {
        let closed = HOSTS.try_with(|h| {
            // The host list is borrowed by whoever called us: the message waits for the next pump, in its place.
            let Ok(mut hosts) = h.try_borrow_mut() else {
                return None;
            };
            Some(step(&mut hosts, msg, &foreground_now))
        });
        let closed = match closed {
            Ok(Some(closed)) => closed,
            Ok(None) => {
                let _ = QUEUE.try_with(|q| q.borrow_mut().push_front(msg));
                break;
            }
            // The thread-local is being destroyed: nobody to handle it.
            Err(_) => Vec::new(),
        };
        for (host, reason) in closed {
            host.close(reason);
        }
    }
    PUMPING.set(false);
}

/// Gives `msg` to the popups it is for (the one window's, or every popup's) and applies what they ask the list for. The
/// popups that are over are returned, out of the list, to be closed outside the borrow.
fn step(
    hosts: &mut Hosts<Host>,
    msg: Msg,
    foreground: &dyn Fn() -> isize,
) -> Vec<(Host, CloseReason)> {
    let mut closed = Vec::new();
    // Decided here, on the list as it is when the message is taken: a popover the user opened since stays open.
    if let Raw::DismissWidget(id) = msg.raw {
        closed.extend(
            hosts
                .take_active_of(id)
                .map(|host| (host, CloseReason::Dismissed)),
        );
        return closed;
    }
    let for_it = |host: &Host| msg.win == 0 || host.owns(msg.win);
    // A press that makes a pinned popup take the foreground: the window to go back to is the user's, resolved through the
    // list before anything is activated (the foreground may be another pinned popup that is about to let it go).
    let user_window = if matches!(msg.raw, Raw::Event(event) if event.is_press())
        && hosts.pinned.iter().any(&for_it)
    {
        hosts.user_window(foreground()).unwrap_or(0)
    } else {
        0
    };
    // A pin request comes from an event of one window, so the active popup and the pinned ones are never both asking
    // to move in one message.
    let active = match hosts.active.as_mut() {
        Some(host) if for_it(host) => host.handle(msg.raw, 0),
        _ => Outcome::Stay,
    };
    let mut pinned = Vec::new();
    for (i, host) in hosts.pinned.iter_mut().enumerate() {
        if for_it(host) {
            let outcome = host.handle(msg.raw, user_window);
            if outcome != Outcome::Stay {
                pinned.push((i, outcome));
            }
        }
    }
    // Last to first, so the indexes of the ones still to do stay right.
    for (i, outcome) in pinned.into_iter().rev() {
        match outcome {
            Outcome::Close(reason) => closed.push((hosts.pinned.remove(i), reason)),
            Outcome::Unpin => {
                hosts.pinned[i].unpin(user_window);
                closed.extend(
                    hosts
                        .unpin(i)
                        .map(|displaced| (displaced, CloseReason::Dismissed)),
                );
            }
            Outcome::Stay | Outcome::Pin => {}
        }
    }
    match active {
        Outcome::Close(reason) => closed.extend(hosts.active.take().map(|host| (host, reason))),
        Outcome::Pin => {
            if let Some(host) = hosts.active.as_mut() {
                host.pin();
            }
            hosts.pin_active();
        }
        Outcome::Stay | Outcome::Unpin => {}
    }
    closed
}
