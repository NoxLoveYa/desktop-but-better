//! The OS side of window tracking (docs/shell-design.md 6.2 and 8): the shell hook window
//! (`RegisterShellHookWindow`, message `SHELLHOOK`, on the UI thread) and out-of-context WinEvent hooks (the window
//! ranges on a hook thread of their own, [`thread`], which posts only top-level windows; the title hooks of the front
//! windows on the UI thread). All only queue a small [`Raw`] record and post one notification message to the window
//! the caller named; the caller's loop turn then calls [`Tracker::process`], which reads the facts it needs and feeds
//! the [`Model`]. Nothing here polls.
//!
//! Like `app_proc`, the procedures never touch the model: explorer may send us messages while one of our own calls
//! waits, so a handler must not run inside a procedure.

use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use windows::{
    core::{w, BOOL, PCWSTR},
    Win32::{
        Foundation::{GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Accessibility::HWINEVENTHOOK,
            Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, EnumWindows, GetAncestor, GetDesktopWindow,
                GetWindowLongPtrW, PostMessageW, RegisterClassExW, GA_PARENT, GA_ROOTOWNER,
                GWL_EXSTYLE, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
                WS_POPUP,
            },
        },
    },
};
mod thread;
mod tracker;

pub use tracker::Tracker;

use super::Hwnd;

const CLASS_NAME: PCWSTR = w!("DesktopButBetter.ShellHook");

// Shell hook codes (`wParam` of SHELLHOOK; `lParam` is the window).
const HSHELL_WINDOWCREATED: u32 = 1;
const HSHELL_WINDOWDESTROYED: u32 = 2;
const HSHELL_WINDOWACTIVATED: u32 = 4;
/// Sent when a window is minimised, maximised or restored (also by a snap). `lParam` is a `SHELLHOOKINFO*`, not a window.
const HSHELL_GETMINRECT: u32 = 5;
const HSHELL_REDRAW: u32 = 6;
/// The keyboard language changed or a new layout was loaded; `lParam` is the layout handle, not a window.
const HSHELL_LANGUAGE: u32 = 8;
const HSHELL_WINDOWREPLACED: u32 = 13;
const HSHELL_WINDOWREPLACING: u32 = 14;
const HSHELL_MONITORCHANGED: u32 = 16;
const HSHELL_RUDEAPPACTIVATED: u32 = 0x8004;
const HSHELL_FLASH: u32 = 0x8006;

// WinEvents.
const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const EVENT_SYSTEM_MOVESIZEEND: u32 = 0x000B;
const EVENT_SYSTEM_MINIMIZESTART: u32 = 0x0016;
const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x0017;
const EVENT_OBJECT_DESTROY: u32 = 0x8001;
const EVENT_OBJECT_SHOW: u32 = 0x8002;
const EVENT_OBJECT_HIDE: u32 = 0x8003;
const EVENT_OBJECT_NAMECHANGE: u32 = 0x800C;
const EVENT_OBJECT_CLOAKED: u32 = 0x8017;
const EVENT_OBJECT_UNCLOAKED: u32 = 0x8018;
const OBJID_WINDOW: i32 = 0;
const WINEVENT_OUTOFCONTEXT: u32 = 0;

/// Raw records beyond this are dropped and the next [`Tracker::process`] scans every window instead.
const QUEUE_CAP: usize = 4096;

/// One thing the system reported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Raw {
    /// A shell hook message.
    Shell { code: u32, hwnd: Hwnd },
    /// A WinEvent on a window object.
    Win { event: u32, hwnd: Hwnd },
}

/// What a [`Raw`] asks of the tracker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Read the window again (new, shown, hidden, cloaked, replaced, redrawn).
    Refresh(Hwnd),
    Destroyed(Hwnd),
    Activated(Hwnd),
    Flash(Hwnd),
    /// Read the title of a window we track.
    Title(Hwnd),
    /// Read the monitor of a window we track.
    Monitor(Hwnd),
    Minimized(Hwnd, bool),
    /// The keyboard language changed or a layout was loaded (the layout handle): the keyboard item reads again.
    Language(isize),
    Ignore,
}

impl Action {
    /// The name of the step that handling this action is timed under (`trace::step`).
    fn step_name(self) -> &'static str {
        match self {
            Action::Refresh(_) => "event refresh",
            Action::Destroyed(_) => "event destroyed",
            Action::Activated(_) => "event activated",
            Action::Flash(_) => "event flash",
            Action::Title(_) => "event title",
            Action::Monitor(_) => "event monitor",
            Action::Minimized(..) => "event minimized",
            Action::Language(_) => "event language",
            Action::Ignore => "event ignored",
        }
    }
}

/// The pure mapping from what the system reported to what the tracker does.
pub fn classify(raw: Raw) -> Action {
    match raw {
        Raw::Shell { code, hwnd } => match code {
            HSHELL_WINDOWCREATED
            | HSHELL_REDRAW
            | HSHELL_WINDOWREPLACED
            | HSHELL_WINDOWREPLACING => Action::Refresh(hwnd),
            HSHELL_WINDOWDESTROYED => Action::Destroyed(hwnd),
            HSHELL_WINDOWACTIVATED | HSHELL_RUDEAPPACTIVATED => Action::Activated(hwnd),
            HSHELL_FLASH => Action::Flash(hwnd),
            HSHELL_MONITORCHANGED => Action::Monitor(hwnd),
            // The "window" is the layout handle.
            HSHELL_LANGUAGE => Action::Language(hwnd),
            _ => Action::Ignore,
        },
        Raw::Win { event, hwnd } => match event {
            EVENT_SYSTEM_FOREGROUND => Action::Activated(hwnd),
            EVENT_SYSTEM_MOVESIZEEND => Action::Monitor(hwnd),
            EVENT_SYSTEM_MINIMIZESTART => Action::Minimized(hwnd, true),
            EVENT_SYSTEM_MINIMIZEEND => Action::Minimized(hwnd, false),
            EVENT_OBJECT_DESTROY => Action::Destroyed(hwnd),
            EVENT_OBJECT_SHOW
            | EVENT_OBJECT_HIDE
            | EVENT_OBJECT_CLOAKED
            | EVENT_OBJECT_UNCLOAKED => Action::Refresh(hwnd),
            EVENT_OBJECT_NAMECHANGE => Action::Title(hwnd),
            _ => Action::Ignore,
        },
    }
}

/// Where the procedures and the hook thread put what they hear. The UI thread and the hook thread ([`thread`]) share
/// one of these; the lock is held for a push or a take only (nothing in it pumps messages).
#[derive(Default)]
struct Shared {
    queue: Vec<Raw>,
    overflow: bool,
    /// A notification is on its way; no second one until the queue is taken.
    posted: bool,
    notify: Option<(isize, u32)>,
    shellhook_msg: u32,
    /// The top-level windows the tracker was told of (a shell hook code, or a window event that passed): the hook
    /// thread lets a `Destroy` through only for these. Entries leave with the window's destroy.
    known: HashSet<Hwnd>,
}

impl Shared {
    fn push(&mut self, raw: Raw) {
        if let Raw::Shell { code, hwnd } = raw {
            if code == HSHELL_WINDOWDESTROYED {
                self.known.remove(&hwnd);
            } else if code != HSHELL_LANGUAGE {
                self.known.insert(hwnd);
            }
        }
        self.enqueue(raw);
    }

    /// A window event of the hook thread: queued when [`thread::hears`] says so. `top_level`: the window's parent is
    /// the desktop (not asked for a `Destroy`). Whether it was queued.
    fn hear(&mut self, event: u32, hwnd: Hwnd, top_level: bool) -> bool {
        if !thread::hears(event, top_level, self.known.contains(&hwnd)) {
            return false;
        }
        if event == EVENT_OBJECT_DESTROY {
            self.known.remove(&hwnd);
        } else if top_level {
            self.known.insert(hwnd);
        }
        self.enqueue(Raw::Win { event, hwnd });
        true
    }

    fn enqueue(&mut self, raw: Raw) {
        if self.queue.len() >= QUEUE_CAP {
            self.overflow = true;
        } else {
            self.queue.push(raw);
        }
        if !self.posted {
            if let Some((hwnd, msg)) = self.notify {
                // SAFETY: a plain call; a window that is gone makes it fail, which is fine.
                let posted =
                    unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), msg, WPARAM(0), LPARAM(0)) }
                        .is_ok();
                // A post that failed will never be answered: the next record posts again.
                self.posted = posted;
            }
        }
    }
}

type SharedState = Arc<Mutex<Shared>>;

thread_local! {
    /// The state of the thread's procedures: the UI thread's and the hook thread's are the same one while a tracker
    /// lives; a thread that has no tracker (a test) has a state of its own.
    static SHARED: RefCell<SharedState> = RefCell::new(SharedState::default());
}

fn with_shared<R>(f: impl FnOnce(&mut Shared) -> R) -> R {
    let state = SHARED.with(|s| s.borrow().clone());
    let mut guard = state.lock().unwrap_or_else(|p| p.into_inner());
    f(&mut guard)
}

fn push(raw: Raw) {
    with_shared(|s| s.push(raw));
}

fn take_queue() -> (Vec<Raw>, bool) {
    with_shared(|s| {
        s.posted = false;
        (
            std::mem::take(&mut s.queue),
            std::mem::take(&mut s.overflow),
        )
    })
}

/// Does this shell hook code say a window changed its size or place without the move/size loop the dock's WinEvent
/// hooks hear (maximise, snap, restore, another monitor)? The dock reads the foreground window again then.
fn changes_placement(code: u32) -> bool {
    matches!(code, HSHELL_GETMINRECT | HSHELL_MONITORCHANGED)
}

unsafe extern "system" fn hook_window_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let shell = with_shared(|s| s.shellhook_msg);
    if msg != 0 && msg == shell {
        let code = wp.0 as u32;
        crate::trace::count("shellhook", code);
        if changes_placement(code) {
            crate::msgs::post_foreground_settling();
        }
        // `lParam` of `HSHELL_GETMINRECT` is a pointer to a `SHELLHOOKINFO`, not a window: never queued as one.
        if code != HSHELL_GETMINRECT {
            push(Raw::Shell { code, hwnd: lp.0 });
        }
        return LRESULT(0);
    }
    // SAFETY: forwarding the message this procedure was called with.
    unsafe { DefWindowProcW(h, msg, wp, lp) }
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
    crate::trace::count("winevent", event);
    if id_object != OBJID_WINDOW || id_child != 0 || h.0.is_null() {
        return;
    }
    crate::trace::count("winevent-window", event);
    push(Raw::Win {
        event,
        hwnd: h.0 as isize,
    });
}

fn is_top_level(h: Hwnd) -> bool {
    // SAFETY: plain calls with a handle by value; `GetAncestor` returns the desktop for a top-level window.
    unsafe { GetAncestor(HWND(h as *mut _), GA_PARENT) == GetDesktopWindow() }
}

fn root_owner(h: Hwnd) -> Hwnd {
    // SAFETY: a plain call with a handle by value.
    unsafe { GetAncestor(HWND(h as *mut _), GA_ROOTOWNER) }.0 as isize
}

unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> BOOL {
    // SAFETY: `lp` is the `&mut Vec<isize>` passed by `top_level_windows`, alive for the whole `EnumWindows` call.
    let list = unsafe { &mut *(lp.0 as *mut Vec<isize>) };
    list.push(h.0 as isize);
    BOOL(1)
}

/// Every top-level window, topmost first.
fn top_level_windows() -> Vec<Hwnd> {
    let mut list: Vec<isize> = Vec::with_capacity(128);
    // SAFETY: the callback only pushes into `list`, which outlives the call.
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut list as *mut Vec<isize> as isize)) };
    list
}

/// `WS_EX_TOPMOST`: an always-on-top window (picture in picture, a sticky note).
fn is_topmost(h: Hwnd) -> bool {
    // SAFETY: a plain call with a handle by value.
    unsafe { GetWindowLongPtrW(HWND(h as *mut _), GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 }
}

/// `GetTickCount` of the last input of the session (keyboard or mouse); `None` when the system does not say.
pub(crate) fn last_input_tick() -> Option<u32> {
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `info` is a live local with its size set, as the call requires.
    unsafe { GetLastInputInfo(&mut info) }
        .as_bool()
        .then_some(info.dwTime)
}

/// Brings a window of a launched app to the front by the shared activation ([`super::focus`]). The fallback that shares
/// the foreground thread's input state is only for the case that the click is still the last input: if the user typed or
/// moved the mouse elsewhere since `click` (a `GetTickCount` value), pulling the app in front of what they work in would
/// steal the focus, and Windows is left to flash the app's taskbar button instead.
fn bring_forward(h: Hwnd, click: u32) {
    super::focus::bring_to_front(h, super::focus::Entitlement::Click { at: click });
}

fn create_hook_window() -> Result<HWND, String> {
    // SAFETY: plain calls with literals; the procedure is `extern "system"`.
    unsafe {
        let instance = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {e}"))?;
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(hook_window_proc),
            hInstance: instance.into(),
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        if RegisterClassExW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err("RegisterClassExW(shell hook window) failed".into());
        }
        // A hidden top-level window (a message-only window does not get the shell hook messages).
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS_NAME,
            w!("desktop-but-better shell hook"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| format!("CreateWindowExW(shell hook window): {e}"))
    }
}

#[cfg(test)]
mod tests;
