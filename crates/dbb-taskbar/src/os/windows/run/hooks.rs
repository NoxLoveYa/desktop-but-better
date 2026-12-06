//! `impl Ctx` for the WinEvent hooks and the shell-process wait handle.

use super::window::{foreground_event_proc, win_event_proc};
use super::{Ctx, HOOK_ABSENT, KNOWN, MAX_KNOWN};
use crate::events::{HookMode, ShellWatch};
use crate::{Error, Result};
use ::windows::Win32::Foundation::CloseHandle;
use ::windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};
use ::windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent};
use ::windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

impl Ctx {
    /// Install or remove the foreground hook: it exists exactly as long as a reveal runs.
    pub(super) fn set_fg_hook(&mut self, want: bool) {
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

    /// Re-read the shell: refresh the hook's taskbar list, then follow the shell with the hook mode and the process
    /// handle (5.4 A, C).
    pub(super) fn resync(&mut self) {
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
    pub(super) fn set_hook_mode(&mut self, mode: HookMode) -> Result<()> {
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
    pub(super) fn set_wait_pid(&mut self, pid: Option<u32>) {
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
}
