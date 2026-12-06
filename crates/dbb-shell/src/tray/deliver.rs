//! What an app is told: the callback messages of a click, hover or key, and their delivery to the icon's window.

use dbb_win::tray::table::{
    callback_params, event_name, NIN_POPUPCLOSE, NIN_POPUPOPEN, WM_CONTEXTMENU, WM_MOUSEMOVE,
    WM_RBUTTONUP,
};
use std::ffi::c_void;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Threading::{
    OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, PostMessageW, ASFW_ANY};

use super::{rects, snapshot, window_alive};

mod menu;
mod probe;

/// One click, hover or key for an app: which window gets which callback events, and where the pointer is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delivery {
    pub hwnd: isize,
    /// The app's process (0: unknown): it is allowed to take the foreground (its menu or its window must be able to).
    pub pid: u32,
    pub callback_msg: u32,
    pub uid: u32,
    pub version: u32,
    /// `WM_*` / `NIN_*` events, in order (`dbb_win::tray::table::click_events`).
    pub events: Vec<u32>,
    /// A screen point of the icon (version 4 sends it in `wParam`; negative on a monitor left of or above the primary).
    pub anchor: (i32, i32),
}

impl Delivery {
    /// `(message, wParam, lParam)` for each event, with the encoding of the icon's version.
    pub fn messages(&self) -> Vec<(u32, usize, isize)> {
        self.events
            .iter()
            .map(|e| {
                let (wp, lp) =
                    callback_params(self.version, *e, self.uid, self.anchor.0, self.anchor.1);
                (self.callback_msg, wp, lp)
            })
            .collect()
    }

    /// The app may be about to open a menu or a window: a click or a key, not a hover (`WM_MOUSEMOVE`, `NIN_POPUPOPEN`,
    /// `NIN_POPUPCLOSE`), which must not hand the foreground to an app that only draws a pop-up.
    pub fn wants_foreground(&self) -> bool {
        self.events
            .iter()
            .any(|e| !matches!(*e, WM_MOUSEMOVE | NIN_POPUPOPEN | NIN_POPUPCLOSE))
    }
}

impl Delivery {
    /// The app is about to open its context menu: a right-click (`WM_RBUTTONUP`) or `WM_CONTEXTMENU`. Only then is the menu
    /// watched for a move to the icon's monitor (`menu`); a left click or a key opens a window or nothing we should touch.
    pub fn opens_menu(&self) -> bool {
        self.events
            .iter()
            .any(|e| matches!(*e, WM_RBUTTONUP | WM_CONTEXTMENU))
    }
}

/// One thing done for an app, in order ([`Delivery::acts`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// `AllowSetForegroundWindow(pid)`: the app may take the foreground for its menu (it calls `SetForegroundWindow(own
    /// window)` before `TrackPopupMenu`). A refusal is logged and not widened: [`Act::AllowAny`] is for an unknown process.
    Allow(u32),
    /// `AllowSetForegroundWindow(ASFW_ANY)` for this click only: the app's process is not known (the dock launch does the same).
    AllowAny,
    /// `PostMessage(hwnd, msg, wp, lp)` to the icon's window.
    Post { msg: u32, wp: usize, lp: isize },
}

impl Delivery {
    /// What is done, in order: for a click or a key the grant to take the foreground comes **before** the first post (the app
    /// reads its message on its own thread, so it may ask for the foreground at once), and never for a hover. A caller that
    /// closes our popover must have done it without giving the foreground back first (`popup::pin::should_restore`).
    pub fn acts(&self) -> Vec<Act> {
        let mut acts = Vec::new();
        if self.wants_foreground() {
            acts.push(if self.pid != 0 {
                Act::Allow(self.pid)
            } else {
                Act::AllowAny
            });
        }
        acts.extend(
            self.messages()
                .into_iter()
                .map(|(msg, wp, lp)| Act::Post { msg, wp, lp }),
        );
        acts
    }
}

/// The grant, as one word for the log.
fn allow(pid: u32) -> String {
    // SAFETY: a plain call with a process id; a failure only means the app's menu may open behind other windows. There is
    // no wider grant to fall back on: `ASFW_ANY` would let any process take the foreground, and it is for pid 0 only.
    match unsafe { AllowSetForegroundWindow(pid) } {
        Ok(()) => format!("pid {pid}"),
        Err(e) => format!("pid {pid} refused ({e})"),
    }
}

/// Carries out [`Delivery::acts`]. Returns how many callbacks were posted. A window that is gone is dropped from the model
/// (the chevron follows). A click or a key logs one debug line: the grant and every message posted, with its `wParam` and
/// `lParam` as the app gets them.
pub fn deliver(d: &Delivery) -> usize {
    if d.callback_msg == 0 || d.hwnd == 0 {
        return 0;
    }
    // The pointer is on this bar: apps that look "the taskbar" up (and read its rectangle) find the strip of this bar.
    rects::strip::follow(d.anchor);
    let hwnd = HWND(d.hwnd as *mut _);
    let (mut posted, mut grant, mut sent) = (0, String::from("none"), Vec::new());
    // Before the posts: the app may show its menu at once. A menu that opens on another monitor than the icon is moved.
    let watching = d.opens_menu() && menu::start(d.pid, d.anchor);
    for act in d.acts() {
        match act {
            Act::Allow(pid) => grant = allow(pid),
            Act::AllowAny => {
                // SAFETY: a plain call.
                grant = match unsafe { AllowSetForegroundWindow(ASFW_ANY) } {
                    Ok(()) => "ASFW_ANY (pid unknown)".into(),
                    Err(e) => format!("ASFW_ANY refused ({e})"),
                };
            }
            Act::Post { msg, wp, lp } => {
                // SAFETY: a plain post; a window that is gone, or one of a higher integrity level (UIPI), refuses it.
                let ok = unsafe { PostMessageW(Some(hwnd), msg, WPARAM(wp), LPARAM(lp)) };
                if let Err(e) = &ok {
                    log::debug!("tray callback {msg:#x} to {:#x}: {e}", d.hwnd);
                }
                posted += usize::from(ok.is_ok());
                sent.push(format!(
                    "{}{}",
                    if ok.is_ok() { "" } else { "FAILED " },
                    describe(d.version, wp, lp)
                ));
            }
        }
    }
    if d.wants_foreground() {
        // `info`, not `debug`: a release build keeps no debug lines, and a click is rare. What an app that shows nothing, or
        // shows its menu in the wrong place, was told is what the owner needs to read.
        log::info!(
            "tray click: hwnd {:#x} pid {} ({}) v{} uid {} callback {:#x} anchor {:?} grant [{grant}] posted {posted}/{}: {}",
            d.hwnd,
            d.pid,
            elevation(d.pid),
            d.version,
            d.uid,
            d.callback_msg,
            d.anchor,
            sent.len(),
            sent.join(", ")
        );
        if posted > 0 {
            probe::later(d.pid);
        }
    }
    if watching && posted == 0 {
        menu::cancel();
    }
    if posted == 0 && !window_alive(d.hwnd) {
        let _ = snapshot();
    }
    posted
}

/// What [`elevation`] says of an elevated process.
const ELEVATED: &str = "elevated";

/// Whether process `pid` is known to run elevated (an app we cannot move a window of: UIPI).
fn is_elevated(pid: u32) -> bool {
    elevation(pid) == ELEVATED
}

/// Whether process `pid` runs elevated, as a word for the log: an elevated app takes no posted message from us (UIPI), and
/// one that cannot be opened is shown as such (that is the same story, an elevated or protected process).
fn elevation(pid: u32) -> &'static str {
    if pid == 0 {
        return "pid unknown";
    }
    // SAFETY: plain calls; every handle opened here is closed here, and `elevation` outlives the query.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return "process not readable";
        };
        let mut token = HANDLE::default();
        let word = if OpenProcessToken(process, TOKEN_QUERY, &mut token).is_ok() {
            let mut elevation = TOKEN_ELEVATION::default();
            let mut got = 0u32;
            let read = GetTokenInformation(
                token,
                TokenElevation,
                Some(&mut elevation as *mut _ as *mut c_void),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut got,
            );
            let _ = CloseHandle(token);
            match read {
                Ok(()) if elevation.TokenIsElevated != 0 => ELEVATED,
                Ok(()) => "not elevated",
                Err(_) => "elevation unknown",
            }
        } else {
            "token not readable"
        };
        let _ = CloseHandle(process);
        word
    }
}

/// `WM_RBUTTONUP(wp 0x…, lp 0x…)`: one posted message for the log (`version` tells where the event is: `lParam` before
/// version 4, its low word from version 4).
pub(super) fn describe(version: u32, wp: usize, lp: isize) -> String {
    let event = if version >= 4 {
        (lp as u32) & 0xFFFF
    } else {
        lp as u32
    };
    format!("{}(wp {wp:#x}, lp {lp:#x})", event_name(event))
}
