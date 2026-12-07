//! `impl Ctx` for the guard's life: construction, first start, reveal and foreground hooks, watchdog, state publish.

use super::super::proc::{self};
use super::super::{now_ms, process_created, wnd, WinShell};
#[cfg(debug_assertions)]
use super::FAULT;
use super::{Ctx, StartBackoff, StartResult};
#[cfg(debug_assertions)]
use crate::events::FAULT_TIMER_ID;
use crate::events::{HookMode, TimerSync};
use crate::guarantees::{Respawn, WatchdogSupervisor, MAX_WATCHDOG_RESPAWNS, SHARED};
use crate::reactor::{Effects, Reactor};
use crate::reveal::Surface;
use crate::supervise::{BarSet, HangGate, Supervisor, TrayHosting};
use crate::sweep::{FileStore, Guard, Identity, Started};
use crate::{Config, Error, Result};
use ::windows::Win32::Foundation::CloseHandle;
#[cfg(debug_assertions)]
use ::windows::Win32::UI::WindowsAndMessaging::SetTimer;

impl Ctx {
    pub(super) fn new(hwnd: isize, cfg: Config) -> Self {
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

    /// The UI is placing an app bar, or the work area changed: explorer re-shows the taskbar meanwhile (5.6).
    pub(super) fn layout_changed(&mut self) {
        if let Some(r) = self.reactor.as_mut() {
            r.layout_changed(now_ms());
        }
    }

    /// `DBB_REVEAL_TASKBAR` (3.6). Ignored once the guard gave up (the taskbar is restored and stays so), while it
    /// shuts down, and while explorer has no taskbar.
    pub(super) fn reveal_taskbar(&mut self, on: bool, point: Option<crate::reveal::Point>) {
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
    pub(super) fn foreground_changed(&mut self, hwnd: isize) {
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
    pub(super) fn watchdog_exited(&mut self) {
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
    pub(super) fn publish(&mut self) {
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
    pub(super) fn begin(&mut self) -> Result<()> {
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

    pub(super) fn try_start(&mut self) -> Result<StartResult> {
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
}
