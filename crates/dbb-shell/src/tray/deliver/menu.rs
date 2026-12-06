//! A tray app's menu that opens on another monitor than its icon is moved under the icon.
//!
//! Some apps place their menu from their own idea of the screen (Logitech G HUB, a v0 icon, clamps what it computes to the
//! origin: its menu opened at (0, 0) of the primary monitor for an icon on the monitor left of it, 2026-12-06). After a click
//! we deliver, the app's process is watched for [`WATCH_MS`]: a small top-level window of it that is shown or moved onto
//! another monitor than the icon's is put where our own menus go (centred on the anchor, at the bar's bottom edge, inside
//! the work area). Every other menu is not touched: nothing is moved unless its monitor is the wrong one. The watch starts
//! for a right-click (`WM_RBUTTONUP`, `WM_CONTEXTMENU`) only, and moves a window only when it looks like a menu: the class
//! `#32768`, or a popup without a caption ([`rule::looks_like_menu`]); an elevated app is left alone (UIPI), and the move is
//! queued (`SWP_ASYNCWINDOWPOS`), so a hung app cannot stall the UI thread.
//!
//! The watch lives on the thread that delivers (the UI thread, which has a message loop): two `SetWinEventHook`s
//! (`EVENT_OBJECT_SHOW`, `EVENT_OBJECT_LOCATIONCHANGE`) filtered to the app's process, out of context, and a thread timer
//! that ends it. A new click replaces the watch. At rest nothing is hooked and no timer runs.
//!
//! Sizes and DPI: the shell is per-monitor DPI aware and everything here is in physical pixels. A window that moves between
//! monitors of different DPI may be resized by its app (`WM_DPICHANGED`), so `SetWindowPos` keeps the size (`SWP_NOSIZE`)
//! and a size that changed after our move makes the window be centred again with its new size (inside the same move cap).

mod rule;

use std::cell::RefCell;
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetAncestor, GetDesktopWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsWindowVisible, KillTimer, SetTimer, SetWindowPos, CHILDID_SELF,
    EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_SHOW, GA_PARENT, GWL_EXSTYLE, GWL_STYLE,
    OBJID_WINDOW, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER,
    WINEVENT_OUTOFCONTEXT,
};

use dbb_win::backdrop::windows_set::class_name;
use rule::{decide, looks_like_menu, Rect, Screen, Seen, Verdict, MAX_MOVES};

/// How long after a click the app's windows are watched.
const WATCH_MS: u32 = 1500;

/// The watch of one click. Dropping it unhooks and stops the timer.
struct Watch {
    pid: u32,
    anchor: (i32, i32),
    screen: Screen,
    /// Visible windows of the process when the click was made, with their rectangles.
    before: HashMap<isize, Rect>,
    /// Size of each window when we last moved it.
    moved_size: HashMap<isize, (i32, i32)>,
    moves: u32,
    hooks: Vec<HWINEVENTHOOK>,
    timer: usize,
}

impl Drop for Watch {
    fn drop(&mut self) {
        for h in self.hooks.drain(..) {
            // SAFETY: the handle came from `SetWinEventHook` on this thread (a watch is dropped where it was made).
            let _ = unsafe { UnhookWinEvent(h) };
        }
        if self.timer != 0 {
            // SAFETY: a thread timer made on this thread; one that already fired is not an error worth a line.
            let _ = unsafe { KillTimer(None, self.timer) };
        }
    }
}

thread_local! {
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

fn rect_of(r: RECT) -> Rect {
    (r.left, r.top, r.right, r.bottom)
}

/// The monitor under `point`: its handle as a number, its rectangle and its work area.
fn screen_at(point: POINT) -> Option<Screen> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: plain calls; `info` is a live local whose `cbSize` is set, as the call requires.
    let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
    // SAFETY: as above.
    let ok = !monitor.is_invalid() && unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool();
    ok.then(|| Screen {
        id: monitor.0 as isize,
        monitor: rect_of(info.rcMonitor),
        work: rect_of(info.rcWork),
    })
}

struct Listing {
    pid: u32,
    found: HashMap<isize, Rect>,
}

unsafe extern "system" fn each_visible(h: HWND, lp: LPARAM) -> BOOL {
    // SAFETY: `lp` is the `Listing` that `visible_windows` keeps alive for the whole enumeration.
    let list = unsafe { &mut *(lp.0 as *mut Listing) };
    let mut pid = 0u32;
    let mut r = RECT::default();
    // SAFETY: plain calls on a handle the system just gave; `pid` and `r` are live locals.
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == list.pid && IsWindowVisible(h).as_bool() && GetWindowRect(h, &mut r).is_ok() {
            list.found.insert(h.0 as isize, rect_of(r));
        }
    }
    BOOL(1)
}

/// The visible top-level windows of process `pid` and where they are.
fn visible_windows(pid: u32) -> HashMap<isize, Rect> {
    let mut list = Listing {
        pid,
        found: HashMap::new(),
    };
    // SAFETY: `list` outlives the call, and the callback only reads and fills it.
    let _ = unsafe {
        EnumWindows(
            Some(each_visible),
            LPARAM(&mut list as *mut Listing as isize),
        )
    };
    list.found
}

/// Starts watching process `pid` after a click at `anchor`, before the callbacks are posted (the app may show its menu at
/// once). Replaces the watch of the last click. `false`: nothing is watched (no process, no place, no monitor, no hook).
pub(super) fn start(pid: u32, anchor: (i32, i32)) -> bool {
    cancel();
    if pid == 0 || anchor == (0, 0) {
        return false;
    }
    if super::is_elevated(pid) {
        // UIPI refuses a move of its window, and the async move would not say so: one line, no watch.
        log::warn!(
            "tray menu of pid {pid} ({}) is elevated: its menu is not moved to the icon's monitor",
            exe_name(pid)
        );
        return false;
    }
    let Some(screen) = screen_at(POINT {
        x: anchor.0,
        y: anchor.1,
    }) else {
        return false;
    };
    let mut watch = Watch {
        pid,
        anchor,
        screen,
        before: visible_windows(pid),
        moved_size: HashMap::new(),
        moves: 0,
        hooks: Vec::new(),
        timer: 0,
    };
    for event in [EVENT_OBJECT_SHOW, EVENT_OBJECT_LOCATIONCHANGE] {
        // SAFETY: `on_event` has the `WINEVENTPROC` signature and only touches this thread's `WATCH`; out of context, it runs
        // from this thread's message loop, never inside another call of ours.
        let hook = unsafe {
            SetWinEventHook(
                event,
                event,
                None,
                Some(on_event),
                pid,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        if hook.is_invalid() {
            log::debug!("tray menu watch: no hook for event {event:#x} of pid {pid}");
            return false;
        }
        watch.hooks.push(hook);
    }
    // SAFETY: a one-shot thread timer (no window); `on_timer` kills it. The watch's `Drop` kills it too.
    watch.timer = unsafe { SetTimer(None, 0, WATCH_MS, Some(on_timer)) };
    if watch.timer == 0 {
        return false;
    }
    WATCH.with(|w| *w.borrow_mut() = Some(watch));
    true
}

/// Ends the watch of this thread (the click posted nothing, or a new one starts).
pub(super) fn cancel() {
    // Dropped outside the borrow: `Drop` calls into the system.
    let old = WATCH.with(|w| w.try_borrow_mut().ok().and_then(|mut w| w.take()));
    drop(old);
}

unsafe extern "system" fn on_timer(_hwnd: HWND, _msg: u32, id: usize, _time: u32) {
    let old = WATCH.with(|w| {
        let mut w = w.try_borrow_mut().ok()?;
        // A timer message of a watch that was replaced may still be queued: it is not this one's end.
        if w.as_ref().is_some_and(|x| x.timer == id) {
            w.take()
        } else {
            None
        }
    });
    drop(old);
}

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    _event: u32,
    h: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != OBJID_WINDOW.0 || id_child != CHILDID_SELF as i32 || h.0.is_null() {
        return;
    }
    let ended = catch_unwind(AssertUnwindSafe(|| {
        WATCH.with(|w| {
            let mut w = w.try_borrow_mut().ok()?;
            let watch = w.as_mut()?;
            if window_event(watch, h) {
                None
            } else {
                w.take()
            }
        })
    }));
    // A watch that gave up is dropped here, outside the borrow.
    drop(ended);
}

/// A window of the watched process was shown or moved. `false`: the watch is over (a move was refused).
fn window_event(watch: &mut Watch, h: HWND) -> bool {
    let key = h.0 as isize;
    let mut r = RECT::default();
    // SAFETY: plain calls with a handle by value; `r` is a live local.
    let (top_level, visible, rect_ok) = unsafe {
        (
            GetAncestor(h, GA_PARENT) == GetDesktopWindow(),
            IsWindowVisible(h).as_bool(),
            GetWindowRect(h, &mut r).is_ok(),
        )
    };
    if !top_level || !visible || !rect_ok || cloaked(h) {
        return true;
    }
    let rect = rect_of(r);
    // SAFETY: a plain read on a handle that may be stale (it then answers 0).
    let style = unsafe { GetWindowLongPtrW(h, GWL_STYLE) } as u32;
    // SAFETY: as above.
    let ex_style = unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) } as u32;
    let seen = Seen {
        menu_like: looks_like_menu(&class_name(key), style, ex_style),
        rect,
        // SAFETY: a plain call with a handle by value.
        monitor: unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) }.0 as isize,
        before: watch.before.get(&key).copied(),
        moved_size: watch.moved_size.get(&key).copied(),
    };
    let Verdict::Move(x, y) = decide(&seen, watch.anchor, &watch.screen, watch.moves) else {
        return true;
    };
    // SAFETY: a call on a window of another process, queued to its thread (`SWP_ASYNCWINDOWPOS`), so a hung app does not
    // stall the UI thread that runs this. Only a queue that refuses (the window is gone) is an error here; an elevated
    // app is skipped when the watch starts (UIPI), not found out here.
    let moved = unsafe {
        SetWindowPos(
            h,
            None,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS,
        )
    };
    if let Err(e) = moved {
        log::warn!(
            "tray menu of pid {} ({}) at {rect:?} is on another monitor and cannot be moved ({e}); not watching it any more",
            watch.pid,
            exe_name(watch.pid)
        );
        return false;
    }
    watch.moves += 1;
    watch
        .moved_size
        .insert(key, (rect.2 - rect.0, rect.3 - rect.1));
    let (w, h) = (rect.2 - rect.0, rect.3 - rect.1);
    if seen.monitor != watch.screen.id {
        log::info!(
            "tray menu of pid {} ({}) opened on another monitor at ({}, {}, {w}, {h}); moved under the icon to ({x}, {y})",
            watch.pid,
            exe_name(watch.pid),
            rect.0,
            rect.1
        );
    } else {
        log::info!(
            "tray menu of pid {} ({}) changed size after the move, now ({}, {}, {w}, {h}); centred under the icon again at ({x}, {y})",
            watch.pid,
            exe_name(watch.pid),
            rect.0,
            rect.1
        );
    }
    watch.moves < MAX_MOVES
}

fn cloaked(h: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: `cloaked` is a live local and the size passed is that of a `u32`, which is what the attribute writes.
    let r = unsafe {
        DwmGetWindowAttribute(
            h,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
    };
    r.is_ok() && cloaked != 0
}

/// The file name of the process's executable (`?` when it cannot be read).
fn exe_name(pid: u32) -> String {
    super::super::exe_of_pid(pid)
        .and_then(|p| {
            Path::new(&p)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "?".into())
}
