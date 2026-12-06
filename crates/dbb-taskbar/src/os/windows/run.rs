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

use super::proc::{self, Acquire};
use super::{now_ms, process_created, session, ui, version, wnd, WinShell};
use crate::events::{
    classify_wake, decode, session_message, show_is_stale, Event, EventSet, HookMode, SessionMsg,
    ShellWatch, TimerCmd, TimerSync, Wake, TIMER_ID, WM_APP_AUTOHIDE_CHECK, WM_APP_FOREGROUND,
    WM_APP_HIDE_SWEEP, WM_APP_SHOW, WM_POWERBROADCAST, WM_SETTINGCHANGE,
};
#[cfg(debug_assertions)]
use crate::events::{FAULT_TIMER_ID, WM_TIMER};
use crate::guarantees::{floor_gate, Respawn, WatchdogSupervisor, MAX_WATCHDOG_RESPAWNS, SHARED};
use crate::reactor::{Effects, Reactor};
use crate::reveal::Surface;
use crate::supervise::{
    accept_bar, decode_ui_message, is_intent_event, Action, BarSet, HangGate, Supervisor,
    TrayHosting, UiMessageIds, UiMsg, MAX_CRASHES, MSG_APPBAR_ADD, MSG_APPBAR_CHANGED,
    MSG_APPBAR_DEL, MSG_QUIT_ALL, MSG_REVEAL_TASKBAR, MSG_TRAY_HOSTING, MSG_UI_READY,
    SPI_SETWORKAREA,
};
use crate::sweep::{FileStore, Guard, Identity, RetryOutcome, Started};
use crate::{Config, Error, Result};
use ::windows::core::{w, PCWSTR};
use ::windows::Win32::Foundation::{
    CloseHandle, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, WAIT_FAILED, WAIT_OBJECT_0, WPARAM,
};
use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use ::windows::Win32::System::Threading::{OpenProcess, INFINITE, PROCESS_SYNCHRONIZE};
use ::windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use ::windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    FindWindowW, KillTimer, MsgWaitForMultipleObjectsEx, PeekMessageW, PostMessageW,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetTimer, CHILDID_SELF,
    EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND, MSG, MSGFLT_ALLOW, MWMO_INPUTAVAILABLE,
    OBJID_WINDOW, PM_REMOVE, QS_ALLINPUT, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_CLOSE,
    WM_DESTROY, WM_QUIT, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};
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

/// Does a restore run from the guard's shutdown (`Event::Close`, `dbb --quit`) check the state file first? Yes once the
/// guard is retired: an earlier attempt was made, and the file may be gone or another process's by now.
fn restore_is_retry(retired: bool) -> bool {
    retired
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

impl Ctx {
    fn new(hwnd: isize, cfg: Config) -> Self {
        Self {
            hwnd,
            cfg,
            reactor: None,
            timer: TimerSync::default(),
            hook: None,
            fg_hook: None,
            shell_proc: None,
            dead_pid: None,
            watchdog: None,
            supervisor: WatchdogSupervisor::new(),
            ui: None,
            ui_path: None,
            ui_started: 0,
            ui_policy: Supervisor::new(),
            bars: BarSet::default(),
            respawn_at: None,
            hang: HangGate::default(),
            tray: TrayHosting::default(),
            hotkey: false,
            retired: false,
            taskbar_restored: false,
            start_unanswered: false,
            start_backoff: StartBackoff::default(),
            ui_grace_ms: 0,
            closed: false,
        }
    }

    /// 3.2: start `dbb-shell.exe --guard <hwnd>` once the guard owns the taskbar (state file written). Without the exe
    /// (or with `--no-shell`) the guard runs as in phase 1.
    fn start_ui(&mut self) {
        if self.cfg.no_shell {
            log::info!("--no-shell: running without the UI");
            return;
        }
        let Some(path) = ui::shell_path() else {
            log::info!("dbb-shell.exe not found next to dbb.exe; running guard-only");
            return;
        };
        self.ui_path = Some(path);
        self.hotkey = ui::register_hotkey(self.hwnd);
        if !self.hotkey {
            log::warn!(
                "Ctrl+Shift+Win+F5 is taken by another program: no hotkey restart of the UI"
            );
        }
        let now = now_ms();
        if !self.spawn_ui(now) {
            self.after_ui_exit(now, 1, 0); // a failed start counts like a crash: no endless loop
        }
    }

    fn spawn_ui(&mut self, now: u64) -> bool {
        let Some(path) = self.ui_path.clone() else {
            return false;
        };
        match ui::UiChild::spawn(&path, self.hwnd) {
            Ok(child) => {
                log::info!("UI started: pid {} ({})", child.pid(), path.display());
                self.ui = Some(child);
                self.ui_started = now;
                self.hang.reset();
                // Our own doing: the fight history and back-off level of the UI before it do not carry over (5.6).
                // 3.7: the Windows taskbar stays until the UI says it shows a bar.
                if let Some(r) = self.reactor.as_mut() {
                    r.ui_started(now);
                }
                true
            }
            Err(e) => {
                log::error!("cannot start the UI ({}): {e}", path.display());
                false
            }
        }
    }

    /// The UI handle was signaled (3.4): remove its stale bars, then respawn or give up.
    fn ui_exited(&mut self, now: u64) {
        let Some(mut child) = self.ui.take() else {
            return;
        };
        let code = child.exit_code().unwrap_or(1);
        let ran = now.saturating_sub(self.ui_started);
        log::warn!(
            "UI (pid {}) exited with code {code:#x} after {ran} ms",
            child.pid()
        );
        drop(child);
        self.remove_stale_bars();
        self.undo_tray_hosting();
        // 3.7: no dbb bar is left on the screen: the Windows taskbar comes back until the next UI shows one.
        if let Some(r) = self.reactor.as_mut() {
            r.ui_down();
        }
        self.after_ui_exit(now, code, ran);
    }

    fn after_ui_exit(&mut self, now: u64, code: u32, ran_ms: u64) {
        match self.ui_policy.on_exit(now, code, ran_ms) {
            Action::Respawn {
                delay_ms: 0,
                counted,
            } => {
                log::info!("respawning the UI now (counted as a crash: {counted})");
                if !self.spawn_ui(now) {
                    self.after_ui_exit(now, 1, 0); // bounded: the second counted exit already waits 1 s
                }
            }
            Action::Respawn { delay_ms, counted } => {
                log::warn!("respawning the UI in {delay_ms} ms (counted as a crash: {counted})");
                self.respawn_at = Some(now + delay_ms);
            }
            Action::GiveUp => self.give_up(),
        }
    }

    /// The respawn timer: runs on every `Event::Timer`, starts the UI when the delay is over.
    fn respawn_if_due(&mut self, now: u64) {
        if self.respawn_at.is_some_and(|t| t <= now) {
            self.respawn_at = None;
            if self.ui.is_none() && !self.spawn_ui(now) {
                self.after_ui_exit(now, 1, 0);
            }
        }
    }

    /// 3.4 step 3: more than 3 abnormal exits in 5 minutes. Restore the taskbar and stay alive without UI; `dbb --quit`
    /// ends the guard. The hook and the timers stop, so the guard idles at zero cost and never hides again.
    fn give_up(&mut self) {
        log::error!(
            "the UI exited abnormally more than {MAX_CRASHES} times in 5 minutes; restoring the taskbar and staying alive without UI (dbb --quit ends the guard)"
        );
        self.retired = true;
        self.respawn_at = None;
        self.release_hotkey();
        self.quiesce();
        self.run_restore(false); // the first attempt (`retired` is set already): unconditional, clears the reactor's timers
    }

    fn release_hotkey(&mut self) {
        if std::mem::take(&mut self.hotkey) {
            ui::unregister_hotkey(self.hwnd);
        }
    }

    /// The UI that ended hosted the notification area (`top_bar.tray`): its `Shell_TrayWnd` died with it, so the apps are told
    /// (`TaskbarCreated`, not to this process) to add their icons to explorer again.
    fn undo_tray_hosting(&mut self) {
        if self.tray.on_ui_exit() {
            let ok = ui::broadcast_taskbar_created_except_self();
            log::warn!(
                "the UI died while it hosted the tray: TaskbarCreated broadcast {}",
                if ok { "posted" } else { "failed" }
            );
        }
    }

    /// `ABM_REMOVE` for every stored bar of the (dead) UI: bounded, on a worker (explorer may be busy).
    fn remove_stale_bars(&mut self) {
        let bars = self.bars.take_all();
        if bars.is_empty() {
            return;
        }
        let n = bars.len();
        if ui::remove_appbars(bars) {
            log::info!("removed {n} stale app bar(s) of the UI");
        } else {
            log::warn!(
                "removing {n} stale app bar(s) did not finish in time; explorer re-lays out later"
            );
        }
    }

    /// 3.4: stop the UI (shutdown): let it leave for `ui_grace_ms`, then terminate it, then clear its bars.
    fn stop_ui(&mut self) {
        if let Some(mut child) = self.ui.take() {
            if !child.wait_exit(self.ui_grace_ms) {
                log::info!("stopping the UI (pid {})", child.pid());
                child.kill();
                child.wait_exit(1000);
            }
        }
        self.remove_stale_bars();
        self.undo_tray_hosting();
    }

    /// 3.4, hang row: on a user-intent wake ask the UI for a sign of life from a worker thread. At most one check at a
    /// time and one per few seconds; needs a registered bar window to message.
    fn maybe_hang_check(&mut self, now: u64) {
        let (Some(ui), Some(bar)) = (self.ui.as_ref(), self.bars.first()) else {
            return;
        };
        if !self.hang.try_begin(now) {
            return;
        }
        if !ui::start_hang_check(bar, ui.pid(), self.hwnd) {
            self.hang.finish();
            log::warn!("cannot start the UI hang check");
        }
    }

    fn kill_ui(&mut self, why: &str) {
        if let Some(child) = self.ui.as_mut() {
            log::warn!("{why}: terminating the UI (pid {})", child.pid());
            child.kill(); // the handle signals; `ui_exited` does the rest
        }
    }

    /// The UI is placing an app bar, or the work area changed: explorer re-shows the taskbar meanwhile (5.6).
    fn layout_changed(&mut self) {
        if let Some(r) = self.reactor.as_mut() {
            r.layout_changed(now_ms());
        }
    }

    /// A message from the UI, the hang check worker or the hotkey (3.3, 3.4).
    fn handle_ui(&mut self, m: UiMsg) -> Flow {
        match m {
            UiMsg::AppBarAdd(h) => {
                let pid = wnd::pid_tid(h).0;
                if !accept_bar(h, pid, self.ui.as_ref().map(ui::UiChild::pid)) {
                    log::warn!(
                        "DBB_APPBAR_ADD {h:#x} refused: its process {pid} is not the UI child"
                    );
                } else if !self.bars.add(h) {
                    log::warn!("DBB_APPBAR_ADD {h:#x} refused: too many bars");
                }
            }
            UiMsg::AppBarDel(h) => self.bars.remove(h),
            UiMsg::AppBarChanged(h) => {
                // Same trust as `AppBarAdd`: only a window of the UI child opens the grace window.
                if accept_bar(h, wnd::pid_tid(h).0, self.ui.as_ref().map(ui::UiChild::pid)) {
                    self.layout_changed();
                }
            }
            UiMsg::UiReady(h) => {
                // Same trust as `AppBarAdd`: only a window of the UI child ends the wait.
                if accept_bar(h, wnd::pid_tid(h).0, self.ui.as_ref().map(ui::UiChild::pid)) {
                    let now = now_ms();
                    let fx = self
                        .reactor
                        .as_mut()
                        .map(Reactor::ui_ready)
                        .unwrap_or_default();
                    self.apply(fx, now);
                } else {
                    log::warn!("DBB_UI_READY {h:#x} refused: its process is not the UI child");
                }
            }
            UiMsg::WorkAreaChanged => self.layout_changed(),
            UiMsg::QuitAll => {
                log::info!("DBB_QUIT_ALL: restoring and exiting");
                self.ui_grace_ms = QUIT_GRACE_MS;
                self.shutdown(true);
                return Flow::Quit;
            }
            UiMsg::RevealTaskbar { on, point } => self.reveal_taskbar(on, point),
            UiMsg::Foreground(h) => self.foreground_changed(h),
            UiMsg::HangResult { pid, hung } => {
                self.hang.finish();
                if hung && self.ui.as_ref().is_some_and(|u| u.pid() == pid) {
                    self.kill_ui("the UI did not answer WM_NULL within 2 s");
                }
            }
            UiMsg::Hotkey => self.kill_ui("restart hotkey"),
            UiMsg::TrayHosting(on) => self.tray.set(on),
        }
        Flow::Continue
    }

    /// `DBB_REVEAL_TASKBAR` (3.6). Ignored once the guard gave up (the taskbar is restored and stays so), while it
    /// shuts down, and while explorer has no taskbar.
    fn reveal_taskbar(&mut self, on: bool, point: Option<crate::reveal::Point>) {
        if self.retired || self.closed {
            log::info!("DBB_REVEAL_TASKBAR({on}): ignored (the guard is not hiding)");
            return;
        }
        if self.reactor.is_none() {
            log::info!("DBB_REVEAL_TASKBAR({on}): ignored (explorer has no taskbar yet)");
            return;
        }
        let now = now_ms();
        if on {
            // Hooked before the taskbar is shown and focused, so the focus change is not missed. A failed hook leaves
            // the safety timeout to end the reveal.
            self.set_fg_hook(true);
        }
        let on_taskbar = on
            && self.reactor.as_mut().is_some_and(|r| {
                crate::os::Shell::foreground_surface(r.guard_mut().shell_mut()) == Surface::Taskbar
            });
        let fx = match self.reactor.as_mut() {
            Some(r) if on => r.reveal_start(now, on_taskbar, point),
            Some(r) => r.reveal_stop(),
            None => return,
        };
        self.apply(fx, now);
    }

    /// The foreground hook saw `hwnd` take the foreground (3.6). Ignored without a reveal.
    fn foreground_changed(&mut self, hwnd: isize) {
        if hwnd == 0 || !self.reactor.as_ref().is_some_and(Reactor::reveal_active) {
            return;
        }
        // Read now, not when the hook saw it: an app that gets ready for its tray menu gives a hidden window the
        // foreground, and the window may be gone by the time this runs.
        let shell_pid = self
            .reactor
            .as_mut()
            .and_then(|r| r.guard_mut().shell_mut().shell_pid());
        let surface = wnd::surface(hwnd, shell_pid);
        log::debug!(
            "reveal: foreground {hwnd:#x} ({}): {surface:?}",
            wnd::class_name(hwnd)
        );
        let now = now_ms();
        let fx = self
            .reactor
            .as_mut()
            .map(|r| r.foreground_changed(now, surface))
            .unwrap_or_default();
        self.apply(fx, now);
    }

    /// Install or remove the foreground hook: it exists exactly as long as a reveal runs.
    fn set_fg_hook(&mut self, want: bool) {
        match (want, self.fg_hook) {
            (true, None) => {
                // SAFETY: the callback is an `extern "system"` function with the WINEVENTPROC signature that never
                // unwinds; out-of-context, so it runs on this thread, from `PeekMessageW`.
                let h = unsafe {
                    SetWinEventHook(
                        EVENT_SYSTEM_FOREGROUND,
                        EVENT_SYSTEM_FOREGROUND,
                        None,
                        Some(foreground_event_proc),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    )
                };
                if h.is_invalid() {
                    log::warn!(
                        "foreground hook failed ({}): the reveal ends by its timeout",
                        ::windows::core::Error::from_thread()
                    );
                } else {
                    self.fg_hook = Some(h);
                }
            }
            (false, Some(h)) => {
                self.fg_hook = None;
                // SAFETY: from `SetWinEventHook` on this thread.
                let _ = unsafe { UnhookWinEvent(h) };
            }
            _ => {}
        }
    }

    /// Unhook, kill the timer, drop the shell wait: the loop reacts to nothing about the taskbar any more.
    fn quiesce(&mut self) {
        self.set_fg_hook(false);
        if let Some((h, _)) = self.hook.take() {
            // SAFETY: from `SetWinEventHook` on this thread.
            let _ = unsafe { UnhookWinEvent(h) };
        }
        kill_timer(self.hwnd);
        self.timer.fired();
        self.set_wait_pid(None);
        KNOWN.set([0; MAX_KNOWN]);
    }

    /// 5.8 steps 2 to 5, once per process: the state file is deleted when everything went through.
    /// A retired guard already tried (and gave its claim back): this one is a retry too, so `dbb --quit` on it checks the
    /// state file first and never overwrites a newer choice or a new instance's file.
    fn restore_taskbar(&mut self) {
        self.run_restore(restore_is_retry(self.retired));
    }

    /// A retired guard retries an incomplete restore: only while the state file still names this process (`--restore`
    /// may have finished, or the user changed auto-hide since; the old value must not overwrite it).
    fn retry_restore(&mut self) {
        self.run_restore(true);
    }

    fn run_restore(&mut self, retry: bool) {
        if self.taskbar_restored {
            return;
        }
        let Some(r) = self.reactor.as_mut() else {
            return;
        };
        // One restore path per process (9.3): the end-session handler may have done it already. It puts auto-hide back
        // but shows no window, and a Restart Manager close (`ENDSESSION_CLOSEAPP`) leaves the session running: show the
        // known taskbar windows here (`ShowWindowAsync` only, never blocks).
        if !SHARED.claim_restore() {
            let shown = r.show_hidden_taskbars().shown;
            log::info!("restore: done by another path; {shown} taskbar window(s) shown");
            self.taskbar_restored = true;
            return;
        }
        let result = if retry {
            r.retry_shutdown()
        } else {
            r.shutdown().map(RetryOutcome::Restored)
        };
        match result {
            Ok(RetryOutcome::Restored(report) | RetryOutcome::RestoredFileKept(report)) => {
                log::info!("restored ({report:?})");
                self.taskbar_restored = true;
                EXIT_ERROR.with(|x| *x.borrow_mut() = None); // an earlier incomplete attempt is made good
            }
            Ok(RetryOutcome::Skipped(claim)) => {
                log::info!(
                    "restore retry: the state file is {claim:?}; nothing sent, the restore is over"
                );
                self.taskbar_restored = true;
                EXIT_ERROR.with(|x| *x.borrow_mut() = None);
            }
            Err(e) => {
                log::error!("restore: {e}");
                // Incomplete (the state file stays): give the claim back, so a retry or `dbb --quit` runs it again.
                SHARED.release_restore();
                set_exit_error(e);
            }
        }
    }

    /// 6.4: after the state file is written, before the first hide. A failure is logged, not fatal: crash coverage is then
    /// the panic hook (it restores in-process while `watchdog_alive` is false) and `dbb --restore`. [Decision: the
    /// guard still runs; refusing to hide because a helper process could not start would make `dbb` unusable.]
    fn spawn_watchdog(&mut self) {
        match proc::spawn_watchdog() {
            Ok(h) => {
                self.watchdog = Some(h);
                SHARED.set_watchdog_alive(true);
                log::info!("watchdog started");
            }
            Err(e) => {
                SHARED.set_watchdog_alive(false);
                log::error!("watchdog could not start ({e}); crashes are covered by the panic hook and dbb --restore only");
            }
        }
    }

    /// The watchdog's handle was signaled (5.4 C): respawn it, at most 3 times per run.
    fn watchdog_exited(&mut self) {
        if let Some(h) = self.watchdog.take() {
            // SAFETY: from `CreateProcessW`, not used again.
            let _ = unsafe { CloseHandle(h) };
        }
        SHARED.set_watchdog_alive(false);
        match self.supervisor.on_exit() {
            Respawn::Yes { attempt } => {
                log::warn!("watchdog exited; respawning ({attempt} of {MAX_WATCHDOG_RESPAWNS})");
                self.spawn_watchdog();
            }
            Respawn::GiveUp => log::error!(
                "watchdog exited {MAX_WATCHDOG_RESPAWNS} times; not respawning it again"
            ),
        }
    }

    /// The atomics the panic hook and the end-session handler read (9.3): the value the state file holds.
    fn publish(&mut self) {
        if let Some(r) = self.reactor.as_mut() {
            SHARED.arm(r.guard_mut().persisted_restore_autohide());
        }
    }

    /// Debug builds: `--debug-panic` / `--debug-crash` fire 5 s after the guard started (10).
    #[cfg(debug_assertions)]
    fn arm_debug_fault(&self) {
        if self.cfg.debug_fault.is_some() {
            FAULT.set(self.cfg.debug_fault);
            // SAFETY: our own window and a fixed id; a null callback delivers `WM_TIMER`.
            let _ = unsafe {
                SetTimer(
                    Some(wnd::hwnd(self.hwnd)),
                    FAULT_TIMER_ID,
                    crate::guarantees::DEBUG_FAULT_DELAY_MS,
                    None,
                )
            };
            log::warn!(
                "debug fault {:?} in {} ms",
                self.cfg.debug_fault,
                crate::guarantees::DEBUG_FAULT_DELAY_MS
            );
        }
    }

    /// First start: the hook (global, ShellAbsent) comes first so no show is missed, then the guard.
    fn begin(&mut self) -> Result<()> {
        self.set_hook_mode(HookMode::ShellAbsent)?;
        match self.try_start()? {
            StartResult::Started(fx) => self.apply(fx, now_ms()),
            StartResult::NoTaskbar => {
                log::info!("explorer has no taskbar yet; waiting for TaskbarCreated");
                self.resync();
            }
            StartResult::NoAnswer => {
                self.start_unanswered = true;
                log::warn!("explorer did not answer ABM_GETSTATE; retrying on the next TaskbarCreated, show, display, settings or resume event, or after 1 s and then with growing waits");
                let now = now_ms();
                self.start_backoff.arm(now);
                self.apply(Effects::default(), now);
                self.resync();
            }
            StartResult::AnotherInstance => return Err(Error::AlreadyRunning),
        }
        Ok(())
    }

    fn try_start(&mut self) -> Result<StartResult> {
        let pid = std::process::id();
        let created = process_created(pid).ok_or(Error::Os {
            code: 0,
            op: "GetProcessTimes (own process)",
        })?;
        let store = FileStore::default_location()
            .ok_or_else(|| Error::StateFile("LOCALAPPDATA is not set".into()))?;
        let started = Guard::start(
            WinShell::new(),
            store,
            self.cfg.timings,
            Identity { pid, created },
            process_created,
        )?;
        Ok(match started {
            Started::Guard(g) => {
                let mut r = Reactor::new(g);
                let fx = r.start();
                self.reactor = Some(r);
                // The state file is written (`Guard::start`); the first hide has not run yet (it is a posted message).
                self.publish();
                self.spawn_watchdog();
                #[cfg(debug_assertions)]
                self.arm_debug_fault();
                self.start_ui();
                StartResult::Started(fx)
            }
            Started::NoTaskbar => StartResult::NoTaskbar,
            Started::NoAnswer => StartResult::NoAnswer,
            Started::AnotherInstance => StartResult::AnotherInstance,
        })
    }

    fn handle(&mut self, ev: Event) -> Flow {
        let now = now_ms();
        match ev {
            Event::Close => {
                self.shutdown(true);
                return Flow::Quit;
            }
            Event::Timer => self.timer.fired(),
            Event::ShellExited => {
                self.dead_pid = self.shell_proc.map(|(pid, _)| pid);
                self.set_wait_pid(None);
            }
            Event::WatchdogExited => {
                self.watchdog_exited();
                return Flow::Continue;
            }
            Event::UiExited => {
                self.ui_exited(now);
                self.apply(Effects::default(), now); // a delayed respawn needs the OS timer
                return Flow::Continue;
            }
            _ => {}
        }
        if self.retired {
            // 3.4 step 3: nothing hides the taskbar again. A restore that was incomplete is tried again on the events that
            // bring explorer back (the claim was given back, so `--quit` retries too).
            if !self.taskbar_restored && retries_restore(ev) {
                self.retry_restore();
            }
            return Flow::Continue;
        }
        if ev == Event::Timer {
            self.respawn_if_due(now);
        }
        if is_intent_event(ev) {
            self.maybe_hang_check(now);
        }
        match self.reactor.as_mut() {
            Some(r) => {
                let fx = r.handle(ev, now);
                self.apply(fx, now);
                self.publish(); // an adoption may have changed the persisted value
            }
            None => {
                // Waiting for explorer (start-up found no taskbar): any sign of a taskbar retries the start.
                let timed_retry = ev == Event::Timer && self.start_backoff.take_due(now);
                let mut fx = Effects::default();
                if timed_retry || retries_start(ev, self.start_unanswered) {
                    let outcome = self.try_start();
                    self.start_unanswered = unanswered_after(self.start_unanswered, &outcome);
                    match outcome {
                        Ok(StartResult::Started(started)) => {
                            self.start_backoff.clear();
                            fx = started;
                        }
                        Ok(StartResult::NoTaskbar) => self.start_backoff.clear(),
                        Ok(StartResult::NoAnswer) => {
                            log::warn!("start: ABM_GETSTATE still unanswered; waiting for the next event or timed retry");
                        }
                        Ok(StartResult::AnotherInstance) => {
                            log::error!("another instance is running; exiting");
                            set_exit_error(Error::AlreadyRunning);
                            self.shutdown(false);
                            return Flow::Quit;
                        }
                        Err(e) => log::error!("start failed, still waiting for explorer: {e}"),
                    }
                    if self.start_unanswered {
                        self.start_backoff.arm(now_ms());
                    }
                }
                // Also re-arms the OS timer for a pending start retry (the one-shot timer that just fired is spent).
                self.apply(fx, now);
                self.resync();
            }
        }
        Flow::Continue
    }

    fn apply(&mut self, fx: Effects, now: u64) {
        // The foreground hook follows the reveal (it ended by a foreground change, a timeout or a restart of explorer).
        if self.fg_hook.is_some() && !self.reactor.as_ref().is_some_and(Reactor::reveal_active) {
            self.set_fg_hook(false);
        }
        if fx.hid {
            // A fresh clock read: `now` was taken before the sweep, which may have waited in `ABM_SETSTATE`.
            LAST_HIDE.set(Some(now_ms() as u32));
        }
        if fx.resync {
            self.resync();
        }
        if fx.kill_ui {
            self.kill_ui("the UI showed no bar in time");
        }
        if fx.post_sweep && !post(WM_APP_HIDE_SWEEP) {
            log::error!("PostMessageW(sweep) failed; sweeping inline");
            defer(Event::Sweep);
        }
        if fx.post_check && !post(WM_APP_AUTOHIDE_CHECK) {
            log::error!("PostMessageW(check) failed; checking inline");
            defer(Event::Check);
        }
        let want = [
            self.reactor.as_ref().and_then(Reactor::next_deadline),
            self.respawn_at,
            self.start_backoff.due,
        ]
        .into_iter()
        .flatten()
        .min();
        match self.timer.sync(want, now) {
            TimerCmd::Keep => {}
            TimerCmd::Set(ms) => {
                // SAFETY: our own window and a fixed id; a null callback delivers `WM_TIMER`. A zero return means no
                // timer: the next event re-arms it (the deadline stays in the reactor).
                if unsafe { SetTimer(Some(wnd::hwnd(self.hwnd)), TIMER_ID, ms, None) } == 0 {
                    log::error!("SetTimer failed");
                    self.timer.fired();
                }
            }
            TimerCmd::Kill => kill_timer(self.hwnd),
        }
    }

    /// Re-read the shell: refresh the hook's taskbar list, then follow the shell with the hook mode and the process
    /// handle (5.4 A, C).
    fn resync(&mut self) {
        let mut known = [0isize; MAX_KNOWN];
        let (have, pid) = match self.reactor.as_mut() {
            Some(r) => {
                let shell = r.guard_mut().shell_mut();
                let list = crate::os::Shell::taskbars(shell);
                for (slot, t) in known.iter_mut().zip(list) {
                    *slot = t.hwnd;
                }
                let have = !list.is_empty();
                (have, shell.shell_pid())
            }
            None => (false, None),
        };
        KNOWN.set(known);
        let watch = ShellWatch::from(have, pid);
        if let Err(e) = self.set_hook_mode(watch.mode) {
            log::error!("{e}");
        }
        self.set_wait_pid(watch.wait_pid.filter(|p| Some(*p) != self.dead_pid));
    }

    /// Switch the hook: install the new one first, then remove the old (5.4 A). On failure the old one stays.
    fn set_hook_mode(&mut self, mode: HookMode) -> Result<()> {
        if self.hook.is_some_and(|(_, m)| m == mode) {
            return Ok(());
        }
        let (pid, flags) = match mode {
            HookMode::ShellPresent(pid) => (pid, WINEVENT_OUTOFCONTEXT),
            HookMode::ShellAbsent => (0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS),
        };
        // SAFETY: the callback is an `extern "system"` function with the WINEVENTPROC signature that never unwinds;
        // out-of-context, so it runs on this thread, from `PeekMessageW`, with no DLL injected anywhere.
        let h = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_SHOW,
                EVENT_OBJECT_SHOW,
                None,
                Some(win_event_proc),
                pid,
                0,
                flags,
            )
        };
        if h.is_invalid() {
            return Err(Error::Os {
                code: ::windows::core::Error::from_thread().code().0,
                op: "SetWinEventHook",
            });
        }
        HOOK_ABSENT.set(mode == HookMode::ShellAbsent);
        if let Some((old, _)) = self.hook.replace((h, mode)) {
            // SAFETY: `old` came from `SetWinEventHook` on this thread and is not used again.
            let _ = unsafe { UnhookWinEvent(old) };
        }
        log::info!("hook mode: {mode:?}");
        Ok(())
    }

    /// Hold a wait handle for exactly this shell process (or none).
    fn set_wait_pid(&mut self, pid: Option<u32>) {
        if self.shell_proc.map(|(p, _)| p) == pid {
            return;
        }
        if let Some((_, h)) = self.shell_proc.take() {
            // SAFETY: opened by `OpenProcess` below and not used again.
            let _ = unsafe { CloseHandle(h) };
        }
        if let Some(pid) = pid {
            // SAFETY: plain call; the handle is closed above or in `shutdown`.
            match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
                Ok(h) => self.shell_proc = Some((pid, h)),
                Err(e) => log::warn!("OpenProcess(shell pid {pid}) failed ({e}); explorer exit is seen through TaskbarCreated only"),
            }
        }
    }

    /// 5.8 step 1 (unhook, kill the timer), then the restore. `restore` is false when nothing was changed.
    fn shutdown(&mut self, restore: bool) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.quiesce();
        self.respawn_at = None;
        self.release_hotkey();
        // 3.4: the UI goes before the restore, and its bars with it.
        self.stop_ui();
        if let Some(h) = self.watchdog.take() {
            // Not killed: it wakes when we exit, finds no state file (or an incomplete restore to finish) and ends itself.
            // SAFETY: from `CreateProcessW`, not used again.
            let _ = unsafe { CloseHandle(h) };
        }
        if restore {
            self.restore_taskbar();
        }
        session::signal_restored(); // lets a waiting console handler return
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

/// Records `ev` and runs everything recorded, unless an outer handler holds the context: then that one runs it.
fn dispatch(ev: Event) {
    defer(ev);
    run_deferred();
}

/// Same for a message from the UI, a worker or the hotkey.
fn dispatch_ui(m: UiMsg) {
    UI_QUEUE.with(|q| q.borrow_mut().push(m));
    run_deferred();
}

fn pop_ui() -> Option<UiMsg> {
    UI_QUEUE.with(|q| {
        let mut q = q.borrow_mut();
        (!q.is_empty()).then(|| q.remove(0))
    })
}

fn run_deferred() {
    let destroy = CTX.with(|c| {
        let Ok(mut slot) = c.try_borrow_mut() else {
            return None;
        };
        let Some(ctx) = slot.as_mut() else {
            DEFERRED.set(EventSet::empty());
            UI_QUEUE.with(|q| q.borrow_mut().clear());
            return None;
        };
        loop {
            let flow = if let Some(m) = pop_ui() {
                ctx.handle_ui(m)
            } else {
                ctx.handle(pop_deferred()?)
            };
            if flow == Flow::Quit {
                DEFERRED.set(EventSet::empty());
                UI_QUEUE.with(|q| q.borrow_mut().clear());
                return Some(ctx.hwnd);
            }
        }
    });
    if let Some(hwnd) = destroy {
        // The borrow is released: `DestroyWindow` re-enters the window procedure (`WM_DESTROY`).
        // SAFETY: our own window, on its own thread.
        let _ = unsafe { DestroyWindow(wnd::hwnd(hwnd)) };
    }
}

/// Debug aid for QA Q30: which `WM_SETTINGCHANGE` a Settings toggle sends. Compiled out of release builds with `log`.
fn log_setting_change(wparam: WPARAM, lparam: LPARAM) {
    if !log::log_enabled!(log::Level::Debug) {
        return;
    }
    let mut text = String::new();
    if lparam.0 != 0 {
        let p = lparam.0 as *const u16;
        for i in 0..64 {
            // SAFETY: for `WM_SETTINGCHANGE`, a non-zero `lParam` points to a NUL-terminated string that is valid for
            // the duration of the call; we stop at the NUL or after 64 units. Debug builds only.
            let u = unsafe { p.add(i).read_volatile() };
            if u == 0 {
                break;
            }
            text.push(char::from_u32(u32::from(u)).unwrap_or('?'));
        }
    }
    log::debug!("WM_SETTINGCHANGE wParam={:#x} lParam={:?}", wparam.0, text);
}

/// `--debug-panic` / `--debug-crash` (10), fired by the one-shot `FAULT_TIMER_ID` timer on the loop thread. The panic is
/// raised inside the window procedure, which cannot unwind: after the hook runs the process aborts, like release builds
/// (`panic = "abort"`). The crash is a write through a null pointer: no code of ours runs afterwards.
#[cfg(debug_assertions)]
fn fire_debug_fault(hwnd: HWND) {
    let _ = unsafe { KillTimer(Some(hwnd), FAULT_TIMER_ID) }; // SAFETY: our own window; one-shot
    match FAULT.get() {
        Some(crate::DebugFault::Panic) => {
            panic!("--debug-panic: deliberate panic on the loop thread")
        }
        Some(crate::DebugFault::Crash) => {
            log::error!("--debug-crash: writing through a null pointer");
            log::logger().flush();
            // SAFETY: deliberately invalid: an access violation is the point of this flag.
            unsafe { std::ptr::null_mut::<u32>().write_volatile(0xDEAD) };
        }
        None => {}
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // 6.5: never veto, and finish the end-session work before returning (the session ends right after).
    match session_message(msg, wparam.0, lparam.0 as usize) {
        Some(SessionMsg::Query) => return LRESULT(1),
        Some(SessionMsg::Ending { close_app }) => {
            session::end_session(close_app);
            return LRESULT(0);
        }
        Some(SessionMsg::Cancelled) => return LRESULT(0),
        None => {}
    }
    #[cfg(debug_assertions)]
    if msg == WM_TIMER && wparam.0 == FAULT_TIMER_ID {
        fire_debug_fault(hwnd);
        return LRESULT(0);
    }
    if let Some(m) = decode_ui_message(UI_IDS.get(), msg, wparam.0, lparam.0) {
        dispatch_ui(m);
        return LRESULT(0);
    }
    let ev = if msg == WM_APP_SHOW {
        let bits = HOOK_BITS.replace(0);

        Some(if bits & HOOK_REDISCOVER != 0 {
            Event::Rediscover
        } else {
            Event::Show
        })
    } else {
        decode(msg, wparam.0, TASKBAR_CREATED.get())
    };
    match ev {
        Some(ev) => {
            if msg == WM_SETTINGCHANGE {
                log_setting_change(wparam, lparam);
                if wparam.0 == SPI_SETWORKAREA {
                    // Queued ahead of the event below, so the grace window is open when its sweep runs.
                    dispatch_ui(UiMsg::WorkAreaChanged);
                }
            }
            if ev == Event::Timer {
                // `SetTimer` repeats: this one is one-shot. The reactor re-arms if deadlines remain.
                kill_timer(wnd::raw(hwnd));
            }
            dispatch(ev);
            LRESULT(isize::from(msg == WM_POWERBROADCAST)) // TRUE grants the broadcast; everything else is 0
        }
        None if msg == WM_DESTROY => {
            // SAFETY: plain call on the loop thread.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: the arguments are the ones we were called with.
        None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// The WinEvent callback (5.4 A): cheapest test first, no allocation, no blocking call, no panic, no log. It never
/// touches the context; it records what it saw and posts one coalesced `WM_APP_SHOW`.
unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    event_time: u32,
) {
    if id_object != OBJID_WINDOW.0 || id_child != CHILDID_SELF as i32 {
        return;
    }
    let h = wnd::raw(hwnd);
    if h == 0 {
        return;
    }
    let bit = if KNOWN.get().contains(&h) {
        // Explorer showed it before our queued hide ran (a slow `ABM_SETSTATE` delays it): that hide undoes this show.
        if show_is_stale(event_time, LAST_HIDE.get()) {
            return;
        }
        HOOK_SHOW
    } else if wnd::is_taskbar_candidate(h, HOOK_ABSENT.get()) {
        HOOK_REDISCOVER
    } else {
        return;
    };
    let before = HOOK_BITS.get();
    HOOK_BITS.set(before | bit);
    if before == 0 && !post(WM_APP_SHOW) {
        HOOK_BITS.set(0); // not posted: let the next event try again
    }
}

/// The foreground hook's callback (3.6), installed only during a reveal: it posts the new foreground window to the
/// hidden window and touches nothing else, like the callback above (the context may be busy in a call into explorer).
unsafe extern "system" fn foreground_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _event_time: u32,
) {
    let h = wnd::raw(hwnd);
    if h != 0 {
        post_with(WM_APP_FOREGROUND, h as usize);
    }
}

fn create_window() -> Result<isize> {
    // SAFETY: plain calls. The class and window are used only on this thread.
    unsafe {
        let module = GetModuleHandleW(None).map_err(|e| Error::Os {
            code: e.code().0,
            op: "GetModuleHandleW",
        })?;
        let instance = HINSTANCE(module.0);
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        // 0 also when the class exists already; `CreateWindowExW` then still works, or reports the real error.
        let _ = RegisterClassExW(&class);
        // A top-level popup that is never shown: it must be top-level to receive the `TaskbarCreated` broadcast
        // (message-only windows do not, 3.4).
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS_NAME,
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )
        .map_err(|e| Error::Os {
            code: e.code().0,
            op: "CreateWindowExW",
        })?;
        Ok(wnd::raw(hwnd))
    }
}

/// 3.4: allow the registered `TaskbarCreated` through UIPI, harmless when not elevated. `WM_SETTINGCHANGE` too: it
/// comes from explorer (medium integrity) and is our auto-hide trigger. `WM_CLOSE` too, so `dbb --quit` from a normal
/// console reaches an instance someone started elevated (7). The `DBB_*` messages too, so an elevated guard still hears
/// its UI (3.3); `DBB_APPBAR_ADD` is checked against the UI's process id, so this adds no trust.
fn allow_messages(hwnd: isize) {
    let tc = TASKBAR_CREATED.get();
    let ids = UI_IDS.get();
    for msg in [
        tc,
        WM_SETTINGCHANGE,
        WM_CLOSE,
        ids.appbar_add,
        ids.appbar_del,
        ids.appbar_changed,
        ids.quit_all,
        ids.reveal_taskbar,
        ids.ui_ready,
        ids.tray_hosting,
    ] {
        if msg == 0 {
            continue;
        }
        // SAFETY: our own window; no struct is requested back.
        if let Err(e) =
            unsafe { ChangeWindowMessageFilterEx(wnd::hwnd(hwnd), msg, MSGFLT_ALLOW, None) }
        {
            log::warn!("ChangeWindowMessageFilterEx({msg:#x}) failed: {e}");
        }
    }
}

/// `RegisterWindowMessageW` for one of the `DBB_*` names; 0 when it fails (the message then never matches).
fn register_message(name: &str) -> u32 {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call.
    let id = unsafe { RegisterWindowMessageW(PCWSTR(wide.as_ptr())) };
    if id == 0 {
        log::warn!("RegisterWindowMessageW({name}) failed: the UI cannot use this message");
    }
    id
}

/// The wait set, in the order [`classify_wake`] expects: `[shell?, watchdog?, ui?]` (5.4 C, shell-design 3.3).
fn wait_handles() -> ([HANDLE; 3], usize, [bool; 3]) {
    let mut set = [HANDLE::default(); 3];
    let (mut n, mut has) = (0, [false; 3]);
    CTX.with(|c| {
        if let Some(ctx) = c.try_borrow().ok().as_deref().and_then(Option::as_ref) {
            let handles = [
                ctx.shell_proc.map(|(_, h)| h),
                ctx.watchdog,
                ctx.ui.as_ref().map(ui::UiChild::handle),
            ];
            for (i, h) in handles.into_iter().enumerate() {
                if let Some(h) = h {
                    set[n] = h;
                    n += 1;
                    has[i] = true;
                }
            }
        }
    });
    (set, n, has)
}

/// Sleep in the kernel until a message or the shell, watchdog or UI process handle arrives (5.4 C): no timeout, no
/// polling.
fn wait() -> Result<Wake> {
    let (set, n, has) = wait_handles();
    let handles = (n > 0).then(|| &set[..n]);
    // SAFETY: `set` outlives the call and its first `n` entries are valid handles; `MWMO_INPUTAVAILABLE` returns for
    // input that was already in the queue.
    let r =
        unsafe { MsgWaitForMultipleObjectsEx(handles, INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
    if r == WAIT_FAILED {
        return Err(Error::Os {
            code: ::windows::core::Error::from_thread().code().0,
            op: "MsgWaitForMultipleObjectsEx",
        });
    }
    r.0.checked_sub(WAIT_OBJECT_0.0)
        .and_then(|i| classify_wake(has, i))
        .ok_or(Error::Os {
            code: r.0 as i32,
            op: "MsgWaitForMultipleObjectsEx (unexpected result)",
        })
}

/// Drain the queue. `true` once `WM_QUIT` was taken.
fn pump() -> bool {
    let mut msg = MSG::default();
    // SAFETY: `msg` outlives the calls; the window procedure is ours.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                return true;
            }
            DispatchMessageW(&msg);
        }
    }
    false
}

fn message_loop() -> Result<()> {
    loop {
        match wait()? {
            Wake::Messages => {
                if pump() {
                    return Ok(());
                }
            }
            Wake::ShellExited => dispatch(Event::ShellExited),
            Wake::WatchdogExited => dispatch(Event::WatchdogExited),
            Wake::UiExited => {
                // The handle wins over the queue in the wait: a `DBB_QUIT_ALL` posted just before the UI left must be
                // taken first, or a clean quit would look like a crash (3.4).
                if pump() {
                    return Ok(());
                }
                dispatch(Event::UiExited);
            }
        }
    }
}

/// `dbb` run: see [`crate::run_on_current_thread`].
pub fn run(cfg: Config) -> Result<()> {
    // Below the build floor: change nothing (10, 14). Then one instance per session (7). The mutex is held to the end.
    let build = version().map(|v| v.build);
    if let Err(e) = floor_gate(build) {
        log::error!("{e}");
        return Err(e);
    }
    let _instance = match proc::acquire_instance()? {
        Acquire::Acquired(m) => m,
        Acquire::AlreadyRunning => return Err(Error::AlreadyRunning),
    };
    session::install();

    let hwnd = create_window()?;
    HIDDEN_HWND.set(hwnd);
    SHARED.set_hwnd(hwnd);
    // SAFETY: plain call with a literal.
    TASKBAR_CREATED.set(unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
    UI_IDS.set(UiMessageIds {
        appbar_add: register_message(MSG_APPBAR_ADD),
        appbar_del: register_message(MSG_APPBAR_DEL),
        appbar_changed: register_message(MSG_APPBAR_CHANGED),
        quit_all: register_message(MSG_QUIT_ALL),
        reveal_taskbar: register_message(MSG_REVEAL_TASKBAR),
        ui_ready: register_message(MSG_UI_READY),
        tray_hosting: register_message(MSG_TRAY_HOSTING),
    });
    allow_messages(hwnd);
    CTX.with(|c| *c.borrow_mut() = Some(Ctx::new(hwnd, cfg)));

    // Nothing has changed on the desktop until `begin` has written the state file (6.1); an error here is clean.
    let begun = CTX.with(|c| match c.borrow_mut().as_mut() {
        Some(ctx) => ctx.begin(),
        None => Ok(()),
    });
    if let Err(e) = begun {
        teardown(hwnd, false);
        return Err(e);
    }
    run_deferred(); // events a sent message left while `begin` held the context
    let looped = message_loop();
    // A normal exit went through `Event::Close`. Any other end of the loop (a failed wait) still restores.
    teardown(hwnd, true);
    looped?;
    match EXIT_ERROR.with(|x| x.borrow_mut().take()) {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

fn teardown(hwnd: isize, restore: bool) {
    let ctx = CTX.with(|c| c.borrow_mut().take());
    if let Some(mut ctx) = ctx {
        ctx.shutdown(restore); // no-op when `Close` did it
    }
    SHARED.set_hwnd(0); // the console handler must not post to a window that is going away
                        // SAFETY: our own window; fails harmlessly when it is already destroyed.
    let _ = unsafe { DestroyWindow(wnd::hwnd(hwnd)) };
}

/// `dbb --quit`: post `WM_CLOSE` to the running instance (7).
pub fn request_quit() -> Result<()> {
    // SAFETY: the class name is a NUL-terminated literal.
    let hwnd = unsafe { FindWindowW(CLASS_NAME, PCWSTR::null()) }.map_err(|_| Error::NotRunning)?;
    // SAFETY: plain call.
    unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) }.map_err(|e| Error::Os {
        code: e.code().0,
        op: "PostMessageW(WM_CLOSE)",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events;
    use ::windows::Win32::UI::WindowsAndMessaging as w32;

    #[test]
    fn message_numbers_of_the_pure_layer_are_the_os_values() {
        assert_eq!(events::WM_CLOSE, w32::WM_CLOSE);
        assert_eq!(events::WM_QUERYENDSESSION, w32::WM_QUERYENDSESSION);
        assert_eq!(events::WM_ENDSESSION, w32::WM_ENDSESSION);
        assert_eq!(
            events::ENDSESSION_CLOSEAPP,
            w32::ENDSESSION_CLOSEAPP as usize
        );
        assert_eq!(events::WM_SETTINGCHANGE, w32::WM_SETTINGCHANGE);
        assert_eq!(events::WM_DISPLAYCHANGE, w32::WM_DISPLAYCHANGE);
        assert_eq!(events::WM_TIMER, w32::WM_TIMER);
        assert_eq!(events::WM_POWERBROADCAST, w32::WM_POWERBROADCAST);
        assert_eq!(events::WM_HOTKEY, w32::WM_HOTKEY);
        assert_eq!(events::WM_APP, w32::WM_APP);
        assert_eq!(
            events::PBT_APMRESUMEAUTOMATIC,
            w32::PBT_APMRESUMEAUTOMATIC as usize
        );
    }

    #[test]
    fn an_unanswered_start_retries_on_settings_and_resume_but_a_plain_wait_does_not() {
        for ev in [
            Event::TaskbarCreated,
            Event::Show,
            Event::Rediscover,
            Event::DisplayChange,
        ] {
            assert!(
                retries_start(ev, false) && retries_start(ev, true),
                "{ev:?}"
            );
        }
        assert!(
            !retries_start(Event::SettingChange, false) && !retries_start(Event::Resume, false)
        );
        assert!(retries_start(Event::SettingChange, true) && retries_start(Event::Resume, true));
        // Never the timer.
        assert!(!retries_start(Event::Timer, true));
    }

    #[test]
    fn a_retired_guard_retries_an_incomplete_restore_on_explorer_events_only() {
        for ev in [Event::TaskbarCreated, Event::SettingChange, Event::Resume] {
            assert!(retries_restore(ev), "{ev:?}");
        }
        assert!(
            !retries_restore(Event::Timer)
                && !retries_restore(Event::Show)
                && !retries_restore(Event::Sweep)
        );
    }

    #[test]
    fn quit_on_a_retired_guard_checks_the_state_file_first() {
        assert!(
            restore_is_retry(true),
            "dbb --quit after an incomplete restore must not overwrite a newer choice"
        );
        assert!(
            !restore_is_retry(false),
            "the first restore is unconditional"
        );
    }

    #[test]
    fn an_error_from_the_start_keeps_the_unanswered_flag() {
        let err = || -> Result<StartResult> { Err(Error::StateFile("x".into())) };
        assert!(
            unanswered_after(true, &err()),
            "the settings/resume retry is not lost"
        );
        assert!(!unanswered_after(false, &err()));
        assert!(unanswered_after(false, &Ok(StartResult::NoAnswer)));
        for was in [false, true] {
            assert!(!unanswered_after(was, &Ok(StartResult::NoTaskbar)));
            assert!(!unanswered_after(
                was,
                &Ok(StartResult::Started(Effects::default()))
            ));
            assert!(!unanswered_after(was, &Ok(StartResult::AnotherInstance)));
        }
    }

    #[test]
    fn the_start_retry_backs_off_once_per_step_then_stops() {
        let mut b = StartBackoff::default();
        let mut now = 10_000u64;
        for ms in [1000u64, 2000, 4000, 8000, 16_000, 30_000] {
            b.arm(now);
            assert_eq!(b.due, Some(now + ms));
            assert!(!b.take_due(now + ms - 1), "not before it is due");
            assert!(b.take_due(now + ms), "due once");
            assert!(!b.take_due(now + ms + 1), "and not again: a one-shot");
            now += ms;
        }
        b.arm(now);
        assert_eq!(b.due, None, "the steps are used up: no more timed retries");
        // A start that went through (or no taskbar) starts the steps over.
        b.clear();
        b.arm(now);
        assert_eq!(b.due, Some(now + 1000));
    }

    #[test]
    fn a_null_window_is_not_a_taskbar_candidate() {
        assert!(!wnd::is_taskbar_candidate(0, false));
        assert!(!wnd::is_taskbar_candidate(0, true));
    }
}
