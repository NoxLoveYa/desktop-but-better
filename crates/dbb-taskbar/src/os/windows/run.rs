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
use super::{now_ms, process_created, session, version, wnd, WinShell};
use crate::events::{
    classify_wake, decode, session_message, show_is_stale, Event, EventSet, HookMode, SessionMsg, ShellWatch, TimerCmd,
    TimerSync, Wake, TIMER_ID, WM_APP_AUTOHIDE_CHECK, WM_APP_HIDE_SWEEP, WM_APP_SHOW, WM_POWERBROADCAST, WM_SETTINGCHANGE,
};
#[cfg(debug_assertions)]
use crate::events::{FAULT_TIMER_ID, WM_TIMER};
use crate::guarantees::{floor_gate, Respawn, WatchdogSupervisor, MAX_WATCHDOG_RESPAWNS, SHARED};
use crate::reactor::{Effects, Reactor};
use crate::sweep::{FileStore, Guard, Identity, Started};
use crate::{Config, Error, Result};
use ::windows::core::{w, PCWSTR};
use ::windows::Win32::Foundation::{CloseHandle, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, WAIT_FAILED, WAIT_OBJECT_0, WPARAM};
use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use ::windows::Win32::System::Threading::{OpenProcess, INFINITE, PROCESS_SYNCHRONIZE};
use ::windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use ::windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, KillTimer,
    MsgWaitForMultipleObjectsEx, PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW,
    SetTimer, CHILDID_SELF, EVENT_OBJECT_SHOW, MSG, MSGFLT_ALLOW, MWMO_INPUTAVAILABLE, OBJID_WINDOW, PM_REMOVE, QS_ALLINPUT,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_CLOSE, WM_DESTROY, WM_QUIT, WNDCLASSEXW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_POPUP,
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
    AnotherInstance,
}

struct Ctx {
    hwnd: isize,
    cfg: Config,
    /// `None` while explorer has no taskbar: nothing was read or changed yet.
    reactor: Option<Reactor<WinShell, FileStore>>,
    timer: TimerSync,
    hook: Option<(HWINEVENTHOOK, HookMode)>,
    /// The shell process and a `SYNCHRONIZE` handle to it (5.4 C); signaled when explorer dies.
    shell_proc: Option<(u32, HANDLE)>,
    /// The pid whose handle was signaled: never wait on it again (the handle would stay signaled).
    dead_pid: Option<u32>,
    /// The watchdog's process handle (5.4 C); signaled when the watchdog dies.
    watchdog: Option<HANDLE>,
    supervisor: WatchdogSupervisor,
    closed: bool,
}

impl Ctx {
    fn new(hwnd: isize, cfg: Config) -> Self {
        Self {
            hwnd,
            cfg,
            reactor: None,
            timer: TimerSync::default(),
            hook: None,
            shell_proc: None,
            dead_pid: None,
            watchdog: None,
            supervisor: WatchdogSupervisor::new(),
            closed: false,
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
            Respawn::GiveUp => log::error!("watchdog exited {MAX_WATCHDOG_RESPAWNS} times; not respawning it again"),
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
            let _ = unsafe { SetTimer(Some(wnd::hwnd(self.hwnd)), FAULT_TIMER_ID, crate::guarantees::DEBUG_FAULT_DELAY_MS, None) };
            log::warn!("debug fault {:?} in {} ms", self.cfg.debug_fault, crate::guarantees::DEBUG_FAULT_DELAY_MS);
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
            StartResult::AnotherInstance => return Err(Error::AlreadyRunning),
        }
        Ok(())
    }

    fn try_start(&mut self) -> Result<StartResult> {
        let pid = std::process::id();
        let created = process_created(pid).ok_or(Error::Os { code: 0, op: "GetProcessTimes (own process)" })?;
        let store = FileStore::default_location().ok_or_else(|| Error::StateFile("LOCALAPPDATA is not set".into()))?;
        let started = Guard::start(WinShell::new(), store, self.cfg.timings, Identity { pid, created }, process_created)?;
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
                StartResult::Started(fx)
            }
            Started::NoTaskbar => StartResult::NoTaskbar,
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
            _ => {}
        }
        match self.reactor.as_mut() {
            Some(r) => {
                let fx = r.handle(ev, now);
                self.apply(fx, now);
                self.publish(); // an adoption may have changed the persisted value
            }
            None => {
                // Waiting for explorer (start-up found no taskbar): any sign of a taskbar retries the start.
                if matches!(ev, Event::TaskbarCreated | Event::Show | Event::Rediscover | Event::DisplayChange) {
                    match self.try_start() {
                        Ok(StartResult::Started(fx)) => self.apply(fx, now),
                        Ok(StartResult::NoTaskbar) => {}
                        Ok(StartResult::AnotherInstance) => {
                            log::error!("another instance is running; exiting");
                            set_exit_error(Error::AlreadyRunning);
                            self.shutdown(false);
                            return Flow::Quit;
                        }
                        Err(e) => log::error!("start failed, still waiting for explorer: {e}"),
                    }
                }
                self.resync();
            }
        }
        Flow::Continue
    }

    fn apply(&mut self, fx: Effects, now: u64) {
        if fx.hid {
            // A fresh clock read: `now` was taken before the sweep, which may have waited in `ABM_SETSTATE`.
            LAST_HIDE.set(Some(now_ms() as u32));
        }
        if fx.resync {
            self.resync();
        }
        if fx.post_sweep && !post(WM_APP_HIDE_SWEEP) {
            log::error!("PostMessageW(sweep) failed; sweeping inline");
            defer(Event::Sweep);
        }
        if fx.post_check && !post(WM_APP_AUTOHIDE_CHECK) {
            log::error!("PostMessageW(check) failed; checking inline");
            defer(Event::Check);
        }
        let want = self.reactor.as_ref().and_then(Reactor::next_deadline);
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
        let h = unsafe { SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(win_event_proc), pid, 0, flags) };
        if h.is_invalid() {
            return Err(Error::Os { code: ::windows::core::Error::from_thread().code().0, op: "SetWinEventHook" });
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
        if let Some((h, _)) = self.hook.take() {
            // SAFETY: from `SetWinEventHook` on this thread.
            let _ = unsafe { UnhookWinEvent(h) };
        }
        kill_timer(self.hwnd);
        self.timer.fired();
        self.set_wait_pid(None);
        if let Some(h) = self.watchdog.take() {
            // Not killed: it wakes when we exit, finds no state file (or an incomplete restore to finish) and ends itself.
            // SAFETY: from `CreateProcessW`, not used again.
            let _ = unsafe { CloseHandle(h) };
        }
        KNOWN.set([0; MAX_KNOWN]);
        if let (true, Some(r)) = (restore, self.reactor.as_mut()) {
            // One restore path per process (9.3): the end-session handler may have done it already.
            if SHARED.claim_restore() {
                match r.shutdown() {
                    Ok(report) => log::info!("quit: restored ({report:?})"),
                    Err(e) => {
                        log::error!("quit: {e}");
                        set_exit_error(e);
                    }
                }
            } else {
                log::info!("quit: the restore was done by another path");
            }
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
    // SAFETY: plain call; any handle value is accepted.
    unsafe { PostMessageW(Some(wnd::hwnd(HIDDEN_HWND.get())), msg, WPARAM(0), LPARAM(0)) }.is_ok()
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

fn run_deferred() {
    let destroy = CTX.with(|c| {
        let Ok(mut slot) = c.try_borrow_mut() else { return None };
        let Some(ctx) = slot.as_mut() else {
            DEFERRED.set(EventSet::empty());
            return None;
        };
        while let Some(ev) = pop_deferred() {
            if ctx.handle(ev) == Flow::Quit {
                DEFERRED.set(EventSet::empty());
                return Some(ctx.hwnd);
            }
        }
        None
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
        Some(crate::DebugFault::Panic) => panic!("--debug-panic: deliberate panic on the loop thread"),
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
    match session_message(msg, wparam.0) {
        Some(SessionMsg::Query) => return LRESULT(1),
        Some(SessionMsg::Ending) => {
            session::end_session();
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
    let ev = if msg == WM_APP_SHOW {
        let bits = HOOK_BITS.replace(0);

        Some(if bits & HOOK_REDISCOVER != 0 { Event::Rediscover } else { Event::Show })
    } else {
        decode(msg, wparam.0, TASKBAR_CREATED.get())
    };
    match ev {
        Some(ev) => {
            if msg == WM_SETTINGCHANGE {
                log_setting_change(wparam, lparam);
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

fn create_window() -> Result<isize> {
    // SAFETY: plain calls. The class and window are used only on this thread.
    unsafe {
        let module = GetModuleHandleW(None).map_err(|e| Error::Os { code: e.code().0, op: "GetModuleHandleW" })?;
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
        .map_err(|e| Error::Os { code: e.code().0, op: "CreateWindowExW" })?;
        Ok(wnd::raw(hwnd))
    }
}

/// 3.4: allow the registered `TaskbarCreated` through UIPI, harmless when not elevated. `WM_SETTINGCHANGE` too: it
/// comes from explorer (medium integrity) and is our auto-hide trigger. `WM_CLOSE` too, so `dbb --quit` from a normal
/// console reaches an instance someone started elevated (7).
fn allow_messages(hwnd: isize) {
    let tc = TASKBAR_CREATED.get();
    for msg in [tc, WM_SETTINGCHANGE, WM_CLOSE] {
        if msg == 0 {
            continue;
        }
        // SAFETY: our own window; no struct is requested back.
        if let Err(e) = unsafe { ChangeWindowMessageFilterEx(wnd::hwnd(hwnd), msg, MSGFLT_ALLOW, None) } {
            log::warn!("ChangeWindowMessageFilterEx({msg:#x}) failed: {e}");
        }
    }
}

/// The wait set, in the order [`classify_wake`] expects: `[shell?, watchdog?]` (5.4 C).
fn wait_handles() -> ([HANDLE; 2], usize, bool, bool) {
    let mut set = [HANDLE::default(); 2];
    let (mut n, mut has_shell, mut has_watchdog) = (0, false, false);
    CTX.with(|c| {
        if let Some(ctx) = c.try_borrow().ok().as_deref().and_then(Option::as_ref) {
            if let Some((_, h)) = ctx.shell_proc {
                set[n] = h;
                n += 1;
                has_shell = true;
            }
            if let Some(h) = ctx.watchdog {
                set[n] = h;
                n += 1;
                has_watchdog = true;
            }
        }
    });
    (set, n, has_shell, has_watchdog)
}

/// Sleep in the kernel until a message or the shell or watchdog process handle arrives (5.4 C): no timeout, no polling.
fn wait() -> Result<Wake> {
    let (set, n, has_shell, has_watchdog) = wait_handles();
    let handles = (n > 0).then(|| &set[..n]);
    // SAFETY: `set` outlives the call and its first `n` entries are valid handles; `MWMO_INPUTAVAILABLE` returns for
    // input that was already in the queue.
    let r = unsafe { MsgWaitForMultipleObjectsEx(handles, INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
    if r == WAIT_FAILED {
        return Err(Error::Os { code: ::windows::core::Error::from_thread().code().0, op: "MsgWaitForMultipleObjectsEx" });
    }
    r.0.checked_sub(WAIT_OBJECT_0.0)
        .and_then(|i| classify_wake(has_shell, has_watchdog, i))
        .ok_or(Error::Os { code: r.0 as i32, op: "MsgWaitForMultipleObjectsEx (unexpected result)" })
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
    unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) }
        .map_err(|e| Error::Os { code: e.code().0, op: "PostMessageW(WM_CLOSE)" })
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
        assert_eq!(events::WM_SETTINGCHANGE, w32::WM_SETTINGCHANGE);
        assert_eq!(events::WM_DISPLAYCHANGE, w32::WM_DISPLAYCHANGE);
        assert_eq!(events::WM_TIMER, w32::WM_TIMER);
        assert_eq!(events::WM_POWERBROADCAST, w32::WM_POWERBROADCAST);
        assert_eq!(events::WM_APP, w32::WM_APP);
        assert_eq!(events::PBT_APMRESUMEAUTOMATIC, w32::PBT_APMRESUMEAUTOMATIC as usize);
    }

    #[test]
    fn a_null_window_is_not_a_taskbar_candidate() {
        assert!(!wnd::is_taskbar_candidate(0, false));
        assert!(!wnd::is_taskbar_candidate(0, true));
    }
}
