//! `impl Ctx` for the way out: quiesce, shutdown and the taskbar restore (docs/taskbar-hide-restore.md 5.8, 9.3).

use super::super::session;
use super::{kill_timer, restore_is_retry, set_exit_error, Ctx, EXIT_ERROR, KNOWN, MAX_KNOWN};
use crate::guarantees::SHARED;
use crate::sweep::RetryOutcome;
use ::windows::Win32::Foundation::CloseHandle;
use ::windows::Win32::UI::Accessibility::UnhookWinEvent;

impl Ctx {
    /// Unhook, kill the timer, drop the shell wait: the loop reacts to nothing about the taskbar any more.
    pub(super) fn quiesce(&mut self) {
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
    pub(super) fn retry_restore(&mut self) {
        self.run_restore(true);
    }

    pub(super) fn run_restore(&mut self, retry: bool) {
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

    /// 5.8 step 1 (unhook, kill the timer), then the restore. `restore` is false when nothing was changed.
    pub(super) fn shutdown(&mut self, restore: bool) {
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
