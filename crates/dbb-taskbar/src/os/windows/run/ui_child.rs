//! `impl Ctx` for the UI child: start, respawn policy, stale bars, hang check, and the messages it sends.

use super::super::{now_ms, ui, wnd};
use super::{stop_grace_ms, Ctx, Flow, QUIT_GRACE_MS};
use crate::reactor::Reactor;
use crate::supervise::{accept_bar, Action, GiveUpWhy, UiMsg, MAX_CRASHES, MAX_RESTARTS};

impl Ctx {
    /// 3.2: start `dbb-shell.exe --guard <hwnd>` once the guard owns the taskbar (state file written). Without the exe
    /// (or with `--no-shell`) the guard runs as in phase 1.
    pub(super) fn start_ui(&mut self) {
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
    pub(super) fn ui_exited(&mut self, now: u64) {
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
            Action::GiveUp(why) => self.give_up(why),
        }
    }

    /// The respawn timer: runs on every `Event::Timer`, starts the UI when the delay is over.
    pub(super) fn respawn_if_due(&mut self, now: u64) {
        if self.respawn_at.is_some_and(|t| t <= now) {
            self.respawn_at = None;
            if self.ui.is_none() && !self.spawn_ui(now) {
                self.after_ui_exit(now, 1, 0);
            }
        }
    }

    /// 3.4 step 3: more than 3 abnormal exits in 5 minutes, or more than 10 restart requests in 10 minutes. Restore the
    /// taskbar and stay alive without UI; `dbb --quit` ends the guard. The hook and the timers stop, so the guard idles at
    /// zero cost and never hides again.
    fn give_up(&mut self, why: GiveUpWhy) {
        match why {
            GiveUpWhy::Crashes => log::error!(
                "the UI exited abnormally more than {MAX_CRASHES} times in 5 minutes; restoring the taskbar and staying alive without UI (dbb --quit ends the guard)"
            ),
            GiveUpWhy::Restarts => log::error!(
                "the UI asked for a restart more than {MAX_RESTARTS} times in 10 minutes; restoring the taskbar and staying alive without UI (dbb --quit ends the guard)"
            ),
        }
        self.retired = true;
        self.respawn_at = None;
        self.release_hotkey();
        self.quiesce();
        self.run_restore(false); // the first attempt (`retired` is set already): unconditional, clears the reactor's timers
    }

    pub(super) fn release_hotkey(&mut self) {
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

    /// 3.4: stop the UI (shutdown): let it leave on its own, then terminate it, then clear its bars. A UI that is already
    /// leaving (`DBB_QUIT_ALL`) gets `ui_grace_ms`; otherwise (`dbb --quit`, Ctrl+C, logoff) it is asked with `WM_CLOSE`
    /// and gets [`QUIT_GRACE_MS`]. The longest this takes is the grace, 1 s for the kill and 0.5 s for the bars: 2 s of the
    /// console handler's `CONSOLE_RESTORE_WAIT_MS` (4 s). The restore runs after it whether or not the UI left, and its
    /// `ABM_GETSTATE` and `ABM_SETSTATE` sends each wait up to `SEND_TIMEOUT_MS` (2 s). One slow send fits; two do not
    /// (2 s + 4 s), and no cap on the grace could change that. The handler then returns at its limit, the restore goes
    /// on in the main thread and the watchdog is the net.
    pub(super) fn stop_ui(&mut self) {
        if let Some(mut child) = self.ui.take() {
            let grace = stop_grace_ms(self.ui_grace_ms, || child.request_close());
            if !child.wait_exit(grace) {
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
    pub(super) fn maybe_hang_check(&mut self, now: u64) {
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

    pub(super) fn kill_ui(&mut self, why: &str) {
        if let Some(child) = self.ui.as_mut() {
            log::warn!("{why}: terminating the UI (pid {})", child.pid());
            child.kill(); // the handle signals; `ui_exited` does the rest
        }
    }

    /// A message from the UI, the hang check worker or the hotkey (3.3, 3.4).
    pub(super) fn handle_ui(&mut self, m: UiMsg) -> Flow {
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
}
