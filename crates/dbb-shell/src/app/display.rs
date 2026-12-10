//! The display item in the app (`docs/display-item.md` 6.3, 7.3, 8): the service's life with `top_bar.display`, the worker's
//! outcomes, the 15 s keep-or-revert of a new display mode with its confirmation popup, and the revert on quit. The rules
//! are `crate::display::Pending` (pure); this file turns them into jobs, a timer and a popup.

use std::time::{Duration, Instant};

use dbb_win::display::topology::{self, Outcome};
use dbb_win::display::{ddc, Job};
use windows::Win32::{
    Foundation::{HANDLE, WAIT_FAILED},
    UI::WindowsAndMessaging::{
        MsgWaitForMultipleObjects, PeekMessageW, MSG, PM_NOREMOVE, PM_QS_SENDMESSAGE,
        QS_SENDMESSAGE,
    },
};

use crate::display::{self, Applied, ModeFailure, QuitStep, Stage};
use crate::msgs::{self, Confirm};

use super::App;

/// How long the quit path waits for the screens to be back as they were: the revert is a mode set, which a slow monitor
/// or a busy driver may take several seconds over.
const QUIT_WAIT: Duration = Duration::from_secs(6);

impl App {
    /// `top_bar.display` changed, or the app started: the item comes or goes, an open display popover closes when it is
    /// gone, and the workers stop unless a mode change still needs them (its revert beats the setting).
    pub(super) fn sync_display(&mut self) {
        display::set_item_on(self.settings.top_bar.display);
        self.top.on_display(&mut self.top_bars, &self.settings);
        self.sync_display_service();
        crate::popup::content_changed();
    }

    /// Nothing runs for the item while it is off and no mode change is pending. While it is on the workers start with the
    /// popover's first job (`display::send`, `ddc::read`) and end on their own after their idle time.
    fn sync_display_service(&self) {
        if !display::service_running() {
            display::stop();
        }
    }

    /// A display worker posted `WM_APP_DISPLAY`, or the confirmation popup answered. The outcomes of a mode change and of a
    /// revert are the app's; the others (`Validated`, `Hdr`) wait for the popover (`display::take_outcomes`). An open
    /// popover reads the state again.
    pub(super) fn on_display(&mut self) {
        msgs::take_display();
        for outcome in topology::take() {
            self.on_display_outcome(outcome);
        }
        for answer in msgs::take_confirms() {
            self.on_confirm(answer);
        }
        crate::popup::content_changed();
    }

    fn on_display_outcome(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Applied { mode, result } => {
                let wait = Duration::from_millis(u64::from(display::REVERT_MS));
                let applied = display::with_pending(|p| {
                    p.applied(mode, result.is_ok(), Instant::now(), wait)
                });
                match (applied, result) {
                    (Applied::Confirm { .. }, _) => {
                        // The deadline is the app's, not the popup's: a popup that fails to open still lets it run out.
                        msgs::set_timer(msgs::TIMER_DISPLAY_REVERT, display::REVERT_MS);
                        self.open_confirm(false);
                    }
                    (Applied::Failed, Err(e)) => {
                        display::set_mode_error(ModeFailure::Switch(mode), e);
                        self.sync_display_service();
                    }
                    _ => {}
                }
            }
            Outcome::Reverted(result) => {
                if let Err(e) = result {
                    // Both restores failed (the worker tried the saved configuration, then the old mode): the new mode
                    // stays, and the popover says so the next time it opens.
                    log::warn!("display: the revert failed: {e}");
                    display::set_mode_error(ModeFailure::Revert, e);
                }
                display::with_pending(|p| p.reverted());
                self.sync_display_service();
            }
            other => display::stash(other),
        }
    }

    /// The answer of the confirmation popup.
    fn on_confirm(&mut self, answer: Confirm) {
        match answer {
            Confirm::Keep => {
                if display::with_pending(|p| p.keep()) {
                    msgs::kill_timer(msgs::TIMER_DISPLAY_REVERT);
                    // The worker keeps the saved configuration until it is told; it sends no outcome back.
                    let _ = topology::send(Job::Keep);
                    self.close_confirm();
                    self.sync_display_service();
                }
            }
            Confirm::Revert => self.revert_display(),
            // An outside click or a focus loss closed it: the question stays on screen, pinned, until it is answered.
            Confirm::Dismissed(token) => {
                let waiting = matches!(display::pending().stage(), Stage::Pending { .. });
                if waiting && token == display::confirm_token() {
                    self.open_confirm(true);
                }
            }
        }
    }

    /// The revert timer ran out (a one-shot: it is killed first, a timer repeats otherwise).
    pub(super) fn on_display_revert_timer(&mut self) {
        msgs::kill_timer(msgs::TIMER_DISPLAY_REVERT);
        if display::with_pending(|p| p.timeout(Instant::now())) {
            self.start_revert();
        }
    }

    /// The user asked for the old mode back (the Revert button, Esc).
    fn revert_display(&mut self) {
        if display::with_pending(|p| p.revert()) {
            msgs::kill_timer(msgs::TIMER_DISPLAY_REVERT);
            self.start_revert();
        }
    }

    /// The state is `Reverting`: the confirmation goes and the worker puts the saved configuration back.
    fn start_revert(&mut self) {
        self.close_confirm();
        if !display::send(Job::Revert) {
            log::warn!("display: no worker to revert the display mode");
            display::with_pending(|p| p.reverted());
            self.sync_display_service();
        }
    }

    /// Opens the confirmation popup at the centre of the primary monitor. `pinned`: after an outside click, so it stays
    /// until answered. A failure is logged; the timer reverts anyway.
    fn open_confirm(&mut self, pinned: bool) {
        let Some((x, y)) = display::confirm_point(&self.monitors) else {
            log::warn!("display: no monitor to show the confirmation on");
            return;
        };
        // The token of the popup that is replaced no longer counts when it closes.
        display::next_confirm_token();
        display::set_confirm_pinned(pinned);
        let request = crate::popover::Request::DisplayConfirm {
            anchor: crate::popup::Anchor::Point { x, y },
        };
        self.open_popover_as(request, pinned);
    }

    /// Closes the confirmation, pinned or not (its own close answers nothing: the token is stale then). Never another
    /// popup: the active one is closed only when it is the confirmation (the user may have opened a popover since).
    fn close_confirm(&mut self) {
        display::next_confirm_token();
        if display::confirm_pinned() {
            crate::popup::close_pinned(display::CONFIRM_ID);
        } else {
            crate::popup::dismiss_widget(display::CONFIRM_ID);
        }
        display::set_confirm_pinned(false);
    }

    /// The monitors changed (`changed`: a display change or a monitor that came, went or moved; a mere scale refresh of a
    /// bar is not one). A display change ends every DDC worker (the handles of a changed topology are not trusted
    /// again), so an open display popover is told: it takes a new snapshot and reads its monitors again. The
    /// confirmation of a pending mode is made again on a monitor that exists: the change it waits for is the one that
    /// moved the monitors.
    pub(super) fn display_monitors_changed(&mut self, changed: bool) {
        if !changed {
            return;
        }
        ddc::stop_all();
        display::mark_snapshot_stale();
        crate::popup::content_changed();
        if matches!(display::pending().stage(), Stage::Pending { .. }) {
            let pinned = display::confirm_pinned();
            self.close_confirm();
            self.open_confirm(pinned);
        }
    }

    /// Before the app quits: a mode that waits for its answer goes back first (`docs/display-item.md` 9), so the user is
    /// not left with a screen they did not keep. Waits for the worker's outcomes, at most [`QUIT_WAIT`]; only a quit with a
    /// change in progress ever waits, and it blocks on the worker's wake-up ([`wait_for_news`]), never on a timer tick. A
    /// normal exit only: a crash, a logoff or a shutdown leaves the new mode, as Win+P would.
    pub(super) fn revert_before_quit(&mut self) {
        if display::pending().quit_step() == QuitStep::Done {
            return;
        }
        // Made before the first look at the outcomes: a notification after it sets the event, one before it is in them.
        // Without it the wait below hears only sent messages and ends at the limit: slower, but the mode still goes back.
        let wake = msgs::wake_event();
        if wake.is_none() {
            log::warn!(
                "display: no event to wait on; the quit waits for sent messages and the limit"
            );
        }
        let end = Instant::now() + QUIT_WAIT;
        loop {
            match display::pending().quit_step() {
                QuitStep::Done => return,
                QuitStep::SendRevert => {
                    msgs::kill_timer(msgs::TIMER_DISPLAY_REVERT);
                    self.close_confirm();
                    if !display::with_pending(|p| p.revert()) {
                        continue;
                    }
                    if !display::send(Job::Revert) {
                        log::warn!("display: no worker to revert the display mode");
                        return;
                    }
                }
                QuitStep::Wait => {}
            }
            let now = Instant::now();
            for outcome in topology::take() {
                display::with_pending(|p| display::settle(p, &outcome, now));
            }
            if display::pending().quit_step() == QuitStep::Done {
                return;
            }
            if now >= end {
                log::warn!("display: the display mode was not reverted in time; leaving");
                return;
            }
            if !wait_for_news(wake, end - now) {
                log::warn!("display: waiting for the display worker failed; leaving");
                return;
            }
        }
    }
}

/// Blocks until the worker's wake-up event is set (`None`: there is none, only the other two ends count), a message is
/// sent to this thread or `timeout` passes. `false` when the wait itself failed. The messages sent to the thread
/// (explorer's, other windows') are handled here so the senders do not stall for the length of the wait; posted ones
/// stay in the queue, where nothing reads them any more.
fn wait_for_news(wake: Option<HANDLE>, timeout: Duration) -> bool {
    let ms = u32::try_from(timeout.as_millis())
        .unwrap_or(u32::MAX)
        .max(1);
    let handles = wake.as_ref().map(std::slice::from_ref);
    // SAFETY: plain calls; `wake` is an event that is never closed, `msg` a local the call fills.
    unsafe {
        let r = MsgWaitForMultipleObjects(handles, false, ms, QS_SENDMESSAGE);
        if r == WAIT_FAILED {
            return false;
        }
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE);
    }
    true
}
