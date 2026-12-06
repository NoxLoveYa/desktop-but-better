//! The event loop on the OS: hidden top-level window, `TaskbarCreated` and its message filter, the WinEvent hook and
//! its two modes, the shell-process wait, the one OS timer, and the `MsgWaitForMultipleObjectsEx` loop
//! (docs/taskbar-hide-restore.md 5.4, 7, 9.3). Build step 6.
//!
//! All state lives in thread-local cells owned by the loop thread (no locks, no cross-thread access). Every decision
//! is in the pure [`crate::reactor::Reactor`] and [`crate::events`]; this module only turns OS signals into
//! [`Event`]s and applies the [`Effects`] that come back.
//!
//! Re-entrancy: `SHAppBarMessage` is a synchronous call into explorer, and while it waits this thread may be handed a
//! *sent* message (a `WM_SETTINGCHANGE` broadcast from explorer). The window procedure then finds the context borrowed:
//! it records the event in `DEFERRED` and returns; the handler that holds the context runs it when it is done.

mod dispatch;
mod hooks;
mod lifecycle;
mod message_loop;
mod restore;
mod ui_child;
mod window;

use super::{ui, wnd, WinShell};
use crate::events::{Event, EventSet, HookMode, TimerSync, TIMER_ID};
use crate::guarantees::WatchdogSupervisor;
use crate::reactor::{Effects, Reactor};
use crate::supervise::{BarSet, HangGate, Supervisor, TrayHosting, UiMessageIds, UiMsg};
use crate::sweep::FileStore;
use crate::{Config, Error, Result};
use ::windows::core::{w, PCWSTR};
use ::windows::Win32::Foundation::{HANDLE, LPARAM, WPARAM};
use ::windows::Win32::UI::Accessibility::HWINEVENTHOOK;
use ::windows::Win32::UI::WindowsAndMessaging::{KillTimer, PostMessageW};
use std::cell::{Cell, RefCell};

/// The hidden window's class (7). `dbb --quit` finds the running instance with it.
const CLASS_NAME: PCWSTR = w!("DesktopButBetter.Dbb");
/// Taskbar windows the hook callback can recognise without any call: one per monitor, 8 is plenty. More fall back to
/// the class test and a rebuild.
const MAX_KNOWN: usize = 8;
/// Bits the hook callback leaves for `WM_APP_SHOW`.
const HOOK_SHOW: u8 = 1;
const HOOK_REDISCOVER: u8 = 2;

thread_local! {
    static CTX: RefCell<Option<Ctx>> = const { RefCell::new(None) };
    static DEFERRED: Cell<EventSet> = const { Cell::new(EventSet::empty()) };
    /// The hook callback's view of the taskbars: `hwnd` values of the cache, 0 = empty slot.
    static KNOWN: Cell<[isize; MAX_KNOWN]> = const { Cell::new([0; MAX_KNOWN]) };
    /// What the callback saw since `WM_APP_SHOW` was last handled; non-zero means a `WM_APP_SHOW` is posted.
    static HOOK_BITS: Cell<u8> = const { Cell::new(0) };
    /// ShellAbsent mode: the callback also checks that the window's process is explorer.
    static HOOK_ABSENT: Cell<bool> = const { Cell::new(true) };
    /// `GetTickCount64` (low 32 bits) after our last hide; the callback drops show events that are not newer (5.5).
    static LAST_HIDE: Cell<Option<u32>> = const { Cell::new(None) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    static HIDDEN_HWND: Cell<isize> = const { Cell::new(0) };
    /// The registered ids of the `DBB_*` messages (3.3); 0 = registration failed.
    static UI_IDS: Cell<UiMessageIds> =
        const { Cell::new(UiMessageIds { appbar_add: 0, appbar_del: 0, appbar_changed: 0, quit_all: 0, reveal_taskbar: 0, ui_ready: 0, tray_hosting: 0 }) };
    /// Messages from the UI, the hang check worker and the hotkey, waiting for the context (like `DEFERRED`).
    static UI_QUEUE: RefCell<Vec<UiMsg>> = const { RefCell::new(Vec::new()) };
    /// An error to return from `run` (an incomplete restore on the way out).
    static EXIT_ERROR: RefCell<Option<Error>> = const { RefCell::new(None) };
}

#[cfg(debug_assertions)]
thread_local! {
    /// The deliberate fault the one-shot `FAULT_TIMER_ID` timer fires (10).
    static FAULT: Cell<Option<crate::DebugFault>> = const { Cell::new(None) };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    Continue,
    Quit,
}

enum StartResult {
    Started(Effects),
    /// Explorer has no taskbar yet: wait for `TaskbarCreated` or a shown taskbar window.
    NoTaskbar,
    /// A taskbar exists but explorer did not answer `ABM_GETSTATE`: retry on the next natural event.
    NoAnswer,
    AnotherInstance,
}

/// While the guard has not started: does `ev` retry the start? `TaskbarCreated`, a shown taskbar window and a display
/// change always do (explorer came up); after a start that got no answer (`unanswered`), a settings change or a resume
/// does too. Never a timer.
fn retries_start(ev: Event, unanswered: bool) -> bool {
    matches!(
        ev,
        Event::TaskbarCreated | Event::Show | Event::Rediscover | Event::DisplayChange
    ) || (unanswered && matches!(ev, Event::SettingChange | Event::Resume))
}

/// While the guard is retired (the taskbar restore ran, or tried): does `ev` retry a restore that was incomplete? The same
/// natural events that bring explorer back; never a timer.
fn retries_restore(ev: Event) -> bool {
    matches!(
        ev,
        Event::TaskbarCreated | Event::SettingChange | Event::Resume
    )
}

/// The `start_unanswered` flag after a start attempt: set by a start that got no answer, cleared by every other answer, and
/// kept by an error (the attempt said nothing about explorer, so the settings/resume retry must not be lost).
fn unanswered_after(was: bool, outcome: &Result<StartResult>) -> bool {
    match outcome {
        Ok(StartResult::NoAnswer) => true,
        Ok(_) => false,
        Err(_) => was,
    }
}

/// The waits before a retry of a start that got no answer, in ms: 1, 2, 4, 8, 16, 30 s, then no more timed retries.
const START_RETRY_STEPS_MS: [u64; 6] = [1000, 2000, 4000, 8000, 16_000, 30_000];

/// The one-shot timer behind the start retry (`Ctx::apply` arms the OS timer for [`StartBackoff::due`]): a taskbar that
/// answers `ABM_GETSTATE` later, without any event, still gets the guard started.
#[derive(Debug, Default)]
struct StartBackoff {
    used: usize,
    due: Option<u64>,
}

impl StartBackoff {
    /// A start got no answer at `now`: the next retry is due after the next wait; none once the steps are used up.
    fn arm(&mut self, now: u64) {
        let wait = START_RETRY_STEPS_MS.get(self.used).copied();
        if wait.is_some() {
            self.used += 1;
        }
        self.due = wait.map(|ms| now + ms);
    }

    /// `true` once when the retry is due at `now`.
    fn take_due(&mut self, now: u64) -> bool {
        let due = self.due.is_some_and(|t| t <= now);
        if due {
            self.due = None;
        }
        due
    }

    /// The start went through, or explorer has no taskbar: nothing is pending and the steps start over.
    fn clear(&mut self) {
        *self = Self::default();
    }
}

struct Ctx {
    hwnd: isize,
    cfg: Config,
    /// `None` while explorer has no taskbar: nothing was read or changed yet.
    reactor: Option<Reactor<WinShell, FileStore>>,
    timer: TimerSync,
    hook: Option<(HWINEVENTHOOK, HookMode)>,
    /// The foreground hook of a reveal (3.6): installed while one runs, never otherwise (no idle cost).
    fg_hook: Option<HWINEVENTHOOK>,
    /// The shell process and a `SYNCHRONIZE` handle to it (5.4 C); signaled when explorer dies.
    shell_proc: Option<(u32, HANDLE)>,
    /// The pid whose handle was signaled: never wait on it again (the handle would stay signaled).
    dead_pid: Option<u32>,
    /// The watchdog's process handle (5.4 C); signaled when the watchdog dies.
    watchdog: Option<HANDLE>,
    supervisor: WatchdogSupervisor,
    /// The UI child (`dbb-shell.exe`, 3.2) and its process handle for the wait set; `None` without UI.
    ui: Option<ui::UiChild>,
    /// Where the UI is started from; `None` for `--no-shell` or when the exe is missing (guard-only).
    ui_path: Option<std::path::PathBuf>,
    /// `now_ms` when the current UI process started.
    ui_started: u64,
    /// The respawn policy (3.4).
    ui_policy: Supervisor,
    /// The UI's app-bar windows (3.3), for the stale `ABM_REMOVE` and the hang check.
    bars: BarSet,
    /// A delayed respawn is due at this `now_ms` (the OS timer is armed for it).
    respawn_at: Option<u64>,
    hang: HangGate,
    /// The UI hosts the notification area (`DBB_TRAY_HOSTING`): when it dies like that, apps are told to go back to explorer.
    tray: TrayHosting,
    /// Ctrl+Shift+Win+F5 is registered.
    hotkey: bool,
    /// Too many abnormal UI exits: the taskbar is restored and the guard idles without UI until `dbb --quit`.
    retired: bool,
    /// The restore ran (or another path did it): never twice.
    taskbar_restored: bool,
    /// The last start found a taskbar that did not answer `ABM_GETSTATE`.
    start_unanswered: bool,
    /// The timed retry of an unanswered start.
    start_backoff: StartBackoff,
    /// How long `shutdown` lets the UI leave on its own before it is terminated (`DBB_QUIT_ALL`: it is leaving).
    ui_grace_ms: u32,
    closed: bool,
}

/// After `DBB_QUIT_ALL` the UI is on its way out: give it this long before it is terminated.
const QUIT_GRACE_MS: u32 = 500;

/// How long `stop_ui` waits for the UI before it is terminated. `leaving_ms`: the grace of a UI that already announced
/// its exit (0 otherwise). Otherwise the UI is asked to close (`ask`); a UI with no window to ask is not waited for.
fn stop_grace_ms(leaving_ms: u32, ask: impl FnOnce() -> bool) -> u32 {
    if leaving_ms > 0 {
        leaving_ms
    } else if ask() {
        QUIT_GRACE_MS
    } else {
        0
    }
}

fn set_exit_error(e: Error) {
    EXIT_ERROR.with(|x| *x.borrow_mut() = Some(e));
}

fn kill_timer(hwnd: isize) {
    // SAFETY: our own window; fails harmlessly when no timer is set.
    let _ = unsafe { KillTimer(Some(wnd::hwnd(hwnd)), TIMER_ID) };
}

/// `PostMessageW` to the hidden window; `false` when the queue is full or the window is gone.
fn post(msg: u32) -> bool {
    post_with(msg, 0)
}

fn post_with(msg: u32, wparam: usize) -> bool {
    // SAFETY: plain call; any handle value is accepted.
    unsafe {
        PostMessageW(
            Some(wnd::hwnd(HIDDEN_HWND.get())),
            msg,
            WPARAM(wparam),
            LPARAM(0),
        )
    }
    .is_ok()
}

fn defer(ev: Event) {
    let mut s = DEFERRED.get();
    s.insert(ev);
    DEFERRED.set(s);
}

fn pop_deferred() -> Option<Event> {
    let mut s = DEFERRED.get();
    let e = s.pop();
    DEFERRED.set(s);
    e
}

#[cfg(test)]
mod tests;

pub use message_loop::{request_quit, run};
