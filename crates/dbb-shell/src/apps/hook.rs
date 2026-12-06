//! The OS side of window tracking, all on the UI thread (docs/shell-design.md 6.2 and 8): the shell hook window
//! (`RegisterShellHookWindow`, message `SHELLHOOK`) and out-of-context WinEvent hooks. Both only queue a small
//! [`Raw`] record and post one notification message to the window the caller named; the caller's loop turn then
//! calls [`Tracker::process`], which reads the facts it needs and feeds the [`Model`]. Nothing here polls.
//!
//! Like `app_proc`, the procedures never touch the model: explorer may send us messages while one of our own calls
//! waits, so a handler must not run inside a procedure.

use std::cell::RefCell;
use std::collections::HashSet;
use std::time::Instant;

use windows::{
    core::{w, BOOL, PCWSTR},
    Win32::{
        Foundation::{GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM},
        System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentProcessId},
        UI::{
            Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
            Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DeregisterShellHookWindow, DestroyWindow,
                EnumWindows, GetAncestor, GetDesktopWindow, GetForegroundWindow, GetWindowLongPtrW,
                GetWindowThreadProcessId, PostMessageW, RegisterClassExW, RegisterShellHookWindow,
                RegisterWindowMessageW, GA_PARENT, GA_ROOTOWNER, GWL_EXSTYLE, WNDCLASSEXW,
                WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
            },
        },
    },
};

use super::identity;
use super::model::{Event, Facts, Model};
use super::pending::{self, Front, Pending, Verdict};
use super::{AppId, Delta, Hwnd, Ms};

const CLASS_NAME: PCWSTR = w!("DesktopButBetter.ShellHook");

// Shell hook codes (`wParam` of SHELLHOOK; `lParam` is the window).
const HSHELL_WINDOWCREATED: u32 = 1;
const HSHELL_WINDOWDESTROYED: u32 = 2;
const HSHELL_WINDOWACTIVATED: u32 = 4;
/// Sent when a window is minimised, maximised or restored (also by a snap). `lParam` is a `SHELLHOOKINFO*`, not a window.
const HSHELL_GETMINRECT: u32 = 5;
const HSHELL_REDRAW: u32 = 6;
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

/// Where the procedures put what they hear. Procedures and the loop run on the same thread.
#[derive(Default)]
struct Shared {
    queue: Vec<Raw>,
    overflow: bool,
    /// A notification is on its way; no second one until the queue is taken.
    posted: bool,
    notify: Option<(isize, u32)>,
    shellhook_msg: u32,
}

thread_local! {
    static SHARED: RefCell<Shared> = RefCell::new(Shared::default());
}

fn push(raw: Raw) {
    SHARED.with(|s| {
        // A procedure re-entered from inside `push` cannot happen (nothing here pumps messages); if it ever did,
        // the record is dropped and the overflow flag asks for a scan.
        let Ok(mut s) = s.try_borrow_mut() else {
            return;
        };
        if s.queue.len() >= QUEUE_CAP {
            s.overflow = true;
        } else {
            s.queue.push(raw);
        }
        if !s.posted {
            if let Some((hwnd, msg)) = s.notify {
                // SAFETY: a plain call; a window that is gone makes it fail, which is fine.
                let posted =
                    unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), msg, WPARAM(0), LPARAM(0)) }
                        .is_ok();
                // A post that failed will never be answered: the next record posts again.
                s.posted = posted;
            }
        }
    });
}

fn take_queue() -> (Vec<Raw>, bool) {
    SHARED.with(|s| {
        let mut s = s.borrow_mut();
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
    let shell = SHARED.with(|s| s.try_borrow().map_or(0, |s| s.shellhook_msg));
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
pub(super) fn last_input_tick() -> Option<u32> {
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `info` is a live local with its size set, as the call requires.
    unsafe { GetLastInputInfo(&mut info) }
        .as_bool()
        .then_some(info.dwTime)
}

/// Brings a window of a launched app to the front. The plain call first (we may have just had the user's input).
/// When that is refused, the fallback the popups use (share the foreground thread's input state for that one call) is
/// only for the case that the click is still the last input: if the user typed or moved the mouse elsewhere since
/// `click` (a `GetTickCount` value), pulling the app in front of what they work in would steal the focus, and Windows
/// is left to flash the app's taskbar button instead.
fn bring_forward(h: Hwnd, click: u32) {
    let hwnd = HWND(h as *mut _);
    // SAFETY: a plain call.
    if unsafe { GetForegroundWindow() } == hwnd {
        return;
    }
    let attach = last_input_tick().is_some_and(|last| !pending::input_after_click(last, click));
    crate::glass_window::raise_foreground(hwnd, attach);
}

/// Owns the hooks and the model. Create it on the UI thread; drop it there.
pub struct Tracker {
    model: Model,
    window: HWND,
    hooks: Vec<HWINEVENTHOOK>,
    /// `EVENT_OBJECT_NAMECHANGE` hooks, one per thread of a front window (see [`Tracker::sync_name_hooks`]).
    name_hooks: Vec<ScopedHook>,
    started: Instant,
    our_pid: u32,
    /// Launches clicked in our dock or menus that wait for their first window (it is brought to the front).
    pending: Pending,
}

/// A WinEvent hook that only hears one thread: (process, thread) and its handle.
struct ScopedHook {
    scope: Scope,
    hook: HWINEVENTHOOK,
}

/// (process id, thread id) of a window.
type Scope = (u32, u32);

/// The scopes to hook and the scopes to unhook so that `have` becomes `wanted` (both without duplicates).
fn scope_diff(wanted: &[Scope], have: &[Scope]) -> (Vec<Scope>, Vec<Scope>) {
    let add = wanted
        .iter()
        .copied()
        .filter(|s| !have.contains(s))
        .collect();
    let remove = have
        .iter()
        .copied()
        .filter(|s| !wanted.contains(s))
        .collect();
    (add, remove)
}

fn thread_of(h: Hwnd) -> Option<Scope> {
    let mut pid = 0u32;
    // SAFETY: `pid` is a live local the call writes through.
    let tid = unsafe { GetWindowThreadProcessId(HWND(h as *mut _), Some(&mut pid)) };
    (tid != 0 && pid != 0).then_some((pid, tid))
}

impl Tracker {
    /// Installs the shell hook window and the WinEvent hooks, scans the open windows, and from now on posts `msg`
    /// to `notify_hwnd` whenever [`Tracker::process`] has something to do (at most one message in flight).
    pub fn start(notify_hwnd: isize, msg: u32) -> Result<Tracker, String> {
        let window = create_hook_window()?;
        // SAFETY: a plain call with a literal.
        let shellhook_msg = unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) };
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            *s = Shared {
                notify: Some((notify_hwnd, msg)),
                shellhook_msg,
                ..Shared::default()
            };
        });
        identity::set_notify(notify_hwnd, msg);
        // SAFETY: our own window.
        if !unsafe { RegisterShellHookWindow(window) }.as_bool() {
            log::warn!("RegisterShellHookWindow failed: the WinEvent hooks are the only source");
        }
        // `EVENT_OBJECT_NAMECHANGE` is not here: it comes from every object of every process (browsers and chat apps
        // report tens per second, 99 % of them for child objects), so it is hooked per front window's thread
        // ([`Tracker::sync_name_hooks`]).
        let ranges = [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ];
        let hooks: Vec<HWINEVENTHOOK> = ranges
            .iter()
            // SAFETY: `on_win_event` has the `WINEVENTPROC` signature and only touches this thread's `SHARED`; an
            // out-of-context hook runs it from this thread's message loop.
            .map(|&(lo, hi)| unsafe {
                SetWinEventHook(
                    lo,
                    hi,
                    None,
                    Some(on_win_event),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            })
            .collect();
        if hooks.iter().any(|h| h.0.is_null()) {
            let mut t = Tracker {
                model: Model::new(),
                window,
                hooks,
                name_hooks: Vec::new(),
                started: Instant::now(),
                our_pid: 0,
                pending: Pending::default(),
            };
            t.stop();
            return Err("SetWinEventHook failed".into());
        }
        let mut t = Tracker {
            model: Model::new(),
            window,
            hooks,
            name_hooks: Vec::new(),
            started: Instant::now(),
            // SAFETY: no preconditions.
            our_pid: unsafe { GetCurrentProcessId() },
            pending: Pending::default(),
        };
        t.rescan();
        Ok(t)
    }

    /// The model: apps, foreground, front app per monitor.
    pub fn model(&self) -> &Model {
        &self.model
    }

    fn now(&self) -> Ms {
        self.started.elapsed().as_millis() as Ms
    }

    /// Takes what the hooks queued and updates the model. Call it on the notification message.
    pub fn process(&mut self) -> Delta {
        let (raws, overflow) = take_queue();
        let mut delta = Delta::default();
        // The clicks come first, so that the waits they start exist before this turn's events are judged. The queue may
        // hold events older than a click (the foreground a menu gave back before it reported its pick): a click carries
        // the foreground window it was made over, and moving to that window does not end its launch.
        self.take_clicks();
        crate::trace::step("tracker clicks");
        if overflow {
            log::warn!("window events overflowed: scanning every window");
            delta.merge(self.rescan());
            crate::trace::step("tracker rescan");
        }
        let now = self.now();
        // Windows that were slow to say who they are have answered: they are seen again.
        for (h, recheck) in identity::take_ready() {
            delta.merge(self.refresh_with(h, now, recheck));
        }
        crate::trace::step("tracker slow identities");
        let mut titles: HashSet<Hwnd> = HashSet::new();
        for raw in raws {
            let action = classify(raw);
            if let Action::Title(h) = action {
                // A burst of name changes: the title is read once, as it is now.
                if !titles.insert(h) {
                    continue;
                }
            }
            delta.merge(self.run(action, now));
            crate::trace::step(action.step_name());
        }
        self.sync_name_hooks();
        crate::trace::step("tracker name hooks");
        delta
    }

    /// Title changes are heard only from the threads of the front windows (one per monitor), the ones the top bars
    /// show; a hook for every thread of the system would wake us for every name change of every object of every app.
    /// Other windows' titles come from `HSHELL_REDRAW` and are read again when the window comes to the front or when
    /// a menu lists them ([`Tracker::refresh_titles`]).
    fn sync_name_hooks(&mut self) {
        let mut wanted: Vec<Scope> = self
            .model
            .front_windows()
            .into_iter()
            .filter_map(thread_of)
            .filter(|(pid, _)| *pid != self.our_pid)
            .collect();
        wanted.sort_unstable();
        wanted.dedup();
        let have: Vec<Scope> = self.name_hooks.iter().map(|h| h.scope).collect();
        let (add, remove) = scope_diff(&wanted, &have);
        for scope in remove {
            if let Some(i) = self.name_hooks.iter().position(|h| h.scope == scope) {
                let old = self.name_hooks.swap_remove(i);
                // SAFETY: the handle came from `SetWinEventHook` on this thread.
                let _ = unsafe { UnhookWinEvent(old.hook) };
            }
        }
        for scope in add {
            // SAFETY: as the hooks in `start`; the process and thread ids scope the hook to that one thread.
            let hook = unsafe {
                SetWinEventHook(
                    EVENT_OBJECT_NAMECHANGE,
                    EVENT_OBJECT_NAMECHANGE,
                    None,
                    Some(on_win_event),
                    scope.0,
                    scope.1,
                    WINEVENT_OUTOFCONTEXT,
                )
            };
            if !hook.0.is_null() {
                self.name_hooks.push(ScopedHook { scope, hook });
            }
        }
    }

    /// Reads the title of every tracked window now. For a menu that lists windows: titles of windows that are not in
    /// front are not followed event by event.
    pub fn refresh_titles(&mut self) -> Delta {
        let now = self.now();
        let mut delta = Delta::default();
        for h in self.model.hwnds() {
            delta.merge(self.model.apply(
                Event::Title {
                    hwnd: h,
                    title: identity::title(h),
                },
                now,
            ));
        }
        delta
    }

    fn run(&mut self, action: Action, now: Ms) -> Delta {
        match action {
            Action::Ignore => Delta::default(),
            Action::Refresh(h) => {
                let was = self.model.contains(h);
                let delta = self.refresh(h, now);
                // A window of any monitor appeared, or went (hidden, cloaked): the auto-hiding docks read the front
                // window of each monitor again (`dock::dodge`).
                if was != self.model.contains(h) {
                    crate::msgs::post_foreground();
                }
                delta
            }
            Action::Destroyed(h) => {
                identity::forget(h);
                let was = self.model.contains(h);
                let delta = self.model.apply(Event::Destroyed(h), now);
                if was {
                    crate::msgs::post_foreground();
                }
                delta
            }
            Action::Activated(h) => {
                let mut delta = Delta::default();
                let mut target = h;
                if h != 0 && !self.model.contains(h) {
                    // It may be a window whose show we have not handled yet, or a dialog of a tracked window.
                    delta.merge(self.refresh(h, now));
                    if !self.model.contains(h) {
                        let owner = root_owner(h);
                        if owner != 0 && self.model.contains(owner) {
                            target = owner;
                        }
                    }
                }
                if h != 0 && !self.pending.is_empty() {
                    // Another window than the click's in front, and not a window of a waiting launch: the user moved on.
                    let ours = thread_of(h).is_some_and(|(pid, _)| pid == self.our_pid);
                    let who = if ours {
                        Vec::new()
                    } else {
                        self.identities_of(&[h, target])
                    };
                    crate::trace::step("process image");
                    self.pending.foreground(h, ours, &who);
                }
                delta.merge(self.model.apply(Event::Activated(target), now));
                // Some windows (WinUI/Chromium shells such as Arc and Dia) may change their text without a name-change
                // event reaching us: the title is read again whenever the window comes to the front [U].
                if target != 0 && self.model.contains(target) {
                    let title = identity::title(target);
                    crate::trace::step("title read");
                    delta.merge(self.model.apply(
                        Event::Title {
                            hwnd: target,
                            title,
                        },
                        now,
                    ));
                    // The window is now the front of its monitor: the docks read the fronts again, after the model
                    // has it (the foreground hook of the fullscreen watcher may have been heard before this).
                    crate::msgs::post_foreground();
                }
                delta
            }
            Action::Flash(h) => {
                let mut delta = Delta::default();
                if !self.model.contains(h) {
                    delta.merge(self.refresh(h, now));
                }
                delta.merge(self.model.apply(Event::Flash(h), now));
                delta
            }
            Action::Title(h) if self.model.contains(h) => self.model.apply(
                Event::Title {
                    hwnd: h,
                    title: identity::title(h),
                },
                now,
            ),
            Action::Monitor(h) if self.model.contains(h) => match identity::monitor_device(h) {
                Some(monitor) => {
                    // The front window of a monitor that does not have the focus moved or was resized.
                    crate::msgs::post_foreground();
                    self.model.apply(Event::Monitor { hwnd: h, monitor }, now)
                }
                None => Delta::default(),
            },
            Action::Minimized(h, minimized) if self.model.contains(h) => {
                crate::msgs::post_foreground();
                self.model
                    .apply(Event::Minimized { hwnd: h, minimized }, now)
            }
            Action::Title(_) | Action::Monitor(_) | Action::Minimized(..) => Delta::default(),
        }
    }

    fn refresh(&mut self, h: Hwnd, now: Ms) -> Delta {
        self.refresh_with(h, now, false)
    }

    /// `recheck`: the window joined under the identity of the slow-answer fallback and its real answer is here; the
    /// identity the model has is not kept, so the answer is read and the window moves to its app if that differs.
    fn refresh_with(&mut self, h: Hwnd, now: Ms, recheck: bool) -> Delta {
        if h == 0 {
            return Delta::default();
        }
        let tracked = self.model.contains(h);
        if !tracked && !is_top_level(h) {
            return Delta::default();
        }
        let known: Option<AppId> = if recheck {
            None
        } else {
            self.model.app_of(h).cloned()
        };
        let facts: Option<Facts> = identity::read(h, self.our_pid, known.as_ref());
        crate::trace::step("identity read");
        let fresh = if tracked {
            None
        } else {
            facts.as_ref().map(|f| (f.id.clone(), f.minimized))
        };
        let mut delta = self.model.apply(Event::Seen { hwnd: h, facts }, now);
        crate::trace::step("model apply");
        if let Some((id, minimized)) = fresh {
            delta.merge(self.on_new_window(h, &id, minimized, now));
        }
        delta
    }

    /// A window that counts appeared. When it belongs to a launch clicked in our dock or menus, it comes to the front
    /// (the launched process may not be allowed to do that itself) and the icon stops bouncing; see
    /// [`Pending::window`] for the windows that are not raised.
    fn on_new_window(&mut self, h: Hwnd, id: &AppId, minimized: bool, now: Ms) -> Delta {
        self.take_clicks();
        if self.pending.is_empty() {
            return Delta::default();
        }
        let front = self.front();
        match self.pending.window(id, minimized, now, &front) {
            Verdict::Ignore => Delta::default(),
            Verdict::Seen(ids) => self.model.stop_starting(&ids),
            Verdict::Raise { ids, click } => {
                bring_forward(h, click);
                crate::trace::step("launch raise");
                self.model.stop_starting(&ids)
            }
        }
    }

    /// Who holds the foreground now.
    fn front(&self) -> Front {
        // SAFETY: no preconditions.
        let h = unsafe { GetForegroundWindow() }.0 as isize;
        match thread_of(h) {
            None => Front::Empty,
            Some((pid, _)) if pid == self.our_pid => Front::Ours,
            Some(_) => Front::Other(self.identities_of(&[h])),
        }
    }

    /// Every identity the foreground window is known by: the app of any of `windows` in the model, and the image of its
    /// process (a splash screen or tool window the model does not count is still the launched app's).
    fn identities_of(&self, windows: &[Hwnd]) -> Vec<AppId> {
        let mut ids: Vec<AppId> = windows
            .iter()
            .filter_map(|&w| self.model.app_of(w).cloned())
            .collect();
        let image = windows
            .first()
            .and_then(|&w| thread_of(w))
            .and_then(|(pid, _)| identity::image_path(pid));
        if let Some(path) = image {
            ids.extend(if AppId::is_explorer_image(&path) {
                Some(AppId::explorer())
            } else {
                AppId::from_path(&path)
            });
        }
        ids
    }

    /// Starts the launches clicked since the last call, and ends the ones that failed.
    fn take_clicks(&mut self) {
        for click in pending::take_clicks() {
            let at = click.at.saturating_duration_since(self.started).as_millis() as Ms;
            // One of our own windows in front at the click is no window to stay at.
            let ours = thread_of(click.window).is_some_and(|(pid, _)| pid == self.our_pid);
            self.pending.start(
                click.ids,
                at,
                if ours { 0 } else { click.window },
                click.tick,
            );
        }
        let failed = pending::take_cancelled();
        if !failed.is_empty() {
            self.pending.cancel(&failed);
        }
    }

    /// Looks at every window again (start-up, overflow, explorer restart) and takes the foreground window.
    pub fn rescan(&mut self) -> Delta {
        let now = self.now();
        let mut list: Vec<(Hwnd, Facts)> = top_level_windows()
            .into_iter()
            .filter_map(|h| identity::read(h, self.our_pid, self.model.app_of(h)).map(|f| (h, f)))
            .collect();
        // The scan order is the model's "most recently active first" until the first activations: an always-on-top
        // window is not taken for the front of its monitor because it is on top (the sort is stable).
        list.sort_by_key(|(h, _)| is_topmost(*h));
        let mut delta = self.model.apply(Event::Scan(list), now);
        // SAFETY: no preconditions.
        let fg = unsafe { GetForegroundWindow() }.0 as isize;
        delta.merge(self.run(Action::Activated(fg), now));
        self.sync_name_hooks();
        delta
    }

    /// `TaskbarCreated`: explorer restarted and forgot the shell hook window.
    pub fn on_taskbar_created(&mut self) -> Delta {
        // SAFETY: our own window.
        if !unsafe { RegisterShellHookWindow(self.window) }.as_bool() {
            log::warn!("RegisterShellHookWindow failed after TaskbarCreated");
        }
        self.rescan()
    }

    /// A launch was started: the dock icon of `id` bounces until its first window (or 10 s).
    pub fn launched(&mut self, id: AppId) -> Delta {
        let now = self.now();
        // The click that started this launch is known before the launch returns: its wait starts now, with the timer.
        self.take_clicks();
        self.model.apply(Event::Launch(id), now)
    }

    /// Milliseconds until the next `starting` state or pending launch ends, for a one-shot timer (at least 1); `None`
    /// when nothing is waiting.
    pub fn next_timeout_ms(&self) -> Option<u32> {
        let now = self.now();
        let deadline = [self.model.next_deadline(), self.pending.next_deadline()]
            .into_iter()
            .flatten()
            .min();
        deadline.map(|d| d.saturating_sub(now).clamp(1, u32::MAX as u64) as u32)
    }

    /// The one-shot timer of [`Tracker::next_timeout_ms`] fired.
    pub fn on_deadline(&mut self) -> Delta {
        let now = self.now();
        self.pending.expire(now);
        self.model.expire(now)
    }

    fn stop(&mut self) {
        let scoped = self.name_hooks.drain(..).map(|h| h.hook);
        for hook in self
            .hooks
            .drain(..)
            .chain(scoped)
            .filter(|h| !h.0.is_null())
        {
            // SAFETY: the handle came from `SetWinEventHook` on this thread.
            let _ = unsafe { UnhookWinEvent(hook) };
        }
        if !self.window.0.is_null() {
            // SAFETY: our own window, destroyed once.
            unsafe {
                let _ = DeregisterShellHookWindow(self.window);
                let _ = DestroyWindow(self.window);
            }
            self.window = HWND::default();
        }
        SHARED.with(|s| *s.borrow_mut() = Shared::default());
        identity::set_notify(0, 0);
    }
}

impl Drop for Tracker {
    fn drop(&mut self) {
        self.stop();
    }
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
mod tests {
    use super::*;

    fn shell(code: u32) -> Action {
        classify(Raw::Shell { code, hwnd: 5 })
    }

    fn win(event: u32) -> Action {
        classify(Raw::Win { event, hwnd: 5 })
    }

    #[test]
    fn a_maximise_snap_or_monitor_change_asks_the_dock_for_a_foreground_read() {
        assert!(changes_placement(HSHELL_GETMINRECT) && changes_placement(HSHELL_MONITORCHANGED));
        for code in [
            HSHELL_WINDOWCREATED,
            HSHELL_WINDOWDESTROYED,
            HSHELL_WINDOWACTIVATED,
            HSHELL_REDRAW,
            HSHELL_FLASH,
            7,
            0x8010,
        ] {
            assert!(!changes_placement(code), "{code}");
        }
    }

    #[test]
    fn shell_hook_codes_map_to_actions() {
        assert_eq!(shell(HSHELL_WINDOWCREATED), Action::Refresh(5));
        assert_eq!(shell(HSHELL_REDRAW), Action::Refresh(5));
        assert_eq!(shell(HSHELL_WINDOWREPLACED), Action::Refresh(5));
        assert_eq!(shell(HSHELL_WINDOWREPLACING), Action::Refresh(5));
        assert_eq!(shell(HSHELL_WINDOWDESTROYED), Action::Destroyed(5));
        assert_eq!(shell(HSHELL_WINDOWACTIVATED), Action::Activated(5));
        assert_eq!(shell(HSHELL_RUDEAPPACTIVATED), Action::Activated(5));
        assert_eq!(shell(HSHELL_FLASH), Action::Flash(5));
        assert_eq!(shell(HSHELL_MONITORCHANGED), Action::Monitor(5));
        // GETMINRECT, TASKMAN, LANGUAGE, SYSMENU, APPCOMMAND ...
        for code in [5, 7, 8, 9, 12, 0x8010] {
            assert_eq!(shell(code), Action::Ignore, "{code}");
        }
    }

    #[test]
    fn win_events_map_to_actions() {
        assert_eq!(win(EVENT_SYSTEM_FOREGROUND), Action::Activated(5));
        assert_eq!(win(EVENT_SYSTEM_MOVESIZEEND), Action::Monitor(5));
        assert_eq!(win(EVENT_SYSTEM_MINIMIZESTART), Action::Minimized(5, true));
        assert_eq!(win(EVENT_SYSTEM_MINIMIZEEND), Action::Minimized(5, false));
        assert_eq!(win(EVENT_OBJECT_DESTROY), Action::Destroyed(5));
        for e in [
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_HIDE,
            EVENT_OBJECT_CLOAKED,
            EVENT_OBJECT_UNCLOAKED,
        ] {
            assert_eq!(win(e), Action::Refresh(5), "{e:#x}");
        }
        assert_eq!(win(EVENT_OBJECT_NAMECHANGE), Action::Title(5));
        assert_eq!(win(0x800B), Action::Ignore);
    }

    #[test]
    fn every_action_has_its_own_step_name() {
        let all = [
            Action::Refresh(1),
            Action::Destroyed(1),
            Action::Activated(1),
            Action::Flash(1),
            Action::Title(1),
            Action::Monitor(1),
            Action::Minimized(1, true),
            Action::Ignore,
        ];
        let names: HashSet<&str> = all.iter().map(|a| a.step_name()).collect();
        assert_eq!(names.len(), all.len());
    }

    #[test]
    fn a_hook_range_never_includes_the_noisy_location_change() {
        // EVENT_OBJECT_DESTROY..=EVENT_OBJECT_HIDE is the only object range with more than one event.
        assert!((EVENT_OBJECT_DESTROY..=EVENT_OBJECT_HIDE).all(|e| e != 0x800B && e != 0x8004));
    }

    #[test]
    fn name_hooks_follow_the_front_threads() {
        let (add, remove) = scope_diff(&[(1, 10), (2, 20)], &[(2, 20), (3, 30)]);
        assert_eq!((add, remove), (vec![(1, 10)], vec![(3, 30)]));
        let (add, remove) = scope_diff(&[(1, 10)], &[(1, 10)]);
        assert!(
            add.is_empty() && remove.is_empty(),
            "nothing changed: no hook is touched"
        );
        let (add, remove) = scope_diff(&[], &[(1, 10)]);
        assert_eq!((add, remove), (vec![], vec![(1, 10)]));
    }

    #[test]
    fn a_notification_that_could_not_be_posted_does_not_stay_in_flight() {
        // A window handle that does not exist: `PostMessageW` fails.
        SHARED.with(|s| {
            *s.borrow_mut() = Shared {
                notify: Some((0x7E57_0007, 0x8000)),
                ..Shared::default()
            }
        });
        push(Raw::Win {
            event: EVENT_OBJECT_SHOW,
            hwnd: 1,
        });
        assert!(
            !SHARED.with(|s| s.borrow().posted),
            "nobody will answer it: the flag stays clear"
        );
        assert_eq!(
            take_queue().0.len(),
            1,
            "the record is kept for the next turn"
        );
        SHARED.with(|s| *s.borrow_mut() = Shared::default());
    }

    #[test]
    fn the_queue_posts_one_notification_and_overflow_asks_for_a_scan() {
        SHARED.with(|s| *s.borrow_mut() = Shared::default());
        // No notify target: records are queued, nothing is posted.
        push(Raw::Win {
            event: EVENT_OBJECT_SHOW,
            hwnd: 1,
        });
        push(Raw::Win {
            event: EVENT_OBJECT_SHOW,
            hwnd: 2,
        });
        let (q, overflow) = take_queue();
        assert_eq!(q.len(), 2);
        assert!(!overflow);
        for i in 0..(QUEUE_CAP + 10) {
            push(Raw::Win {
                event: EVENT_OBJECT_SHOW,
                hwnd: i as isize + 1,
            });
        }
        let (q, overflow) = take_queue();
        assert_eq!(q.len(), QUEUE_CAP);
        assert!(overflow);
        assert!(!take_queue().1);
    }
}
