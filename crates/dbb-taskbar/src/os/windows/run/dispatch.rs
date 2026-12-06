//! `impl Ctx::handle` and `apply`, and the re-entrancy queues that feed them.

use super::super::{now_ms, wnd};
use super::{
    defer, kill_timer, pop_deferred, post, retries_restore, retries_start, set_exit_error,
    unanswered_after, Ctx, Flow, StartResult, CTX, DEFERRED, LAST_HIDE, UI_QUEUE,
};
use crate::events::{
    Event, EventSet, TimerCmd, TIMER_ID, WM_APP_AUTOHIDE_CHECK, WM_APP_HIDE_SWEEP,
};
use crate::reactor::{Effects, Reactor};
use crate::supervise::{is_intent_event, UiMsg};
use crate::Error;
use ::windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, SetTimer};

impl Ctx {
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

    pub(super) fn apply(&mut self, fx: Effects, now: u64) {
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
}

/// Records `ev` and runs everything recorded, unless an outer handler holds the context: then that one runs it.
pub(super) fn dispatch(ev: Event) {
    defer(ev);
    run_deferred();
}

/// Same for a message from the UI, a worker or the hotkey.
pub(super) fn dispatch_ui(m: UiMsg) {
    UI_QUEUE.with(|q| q.borrow_mut().push(m));
    run_deferred();
}

fn pop_ui() -> Option<UiMsg> {
    UI_QUEUE.with(|q| {
        let mut q = q.borrow_mut();
        (!q.is_empty()).then(|| q.remove(0))
    })
}

pub(super) fn run_deferred() {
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
