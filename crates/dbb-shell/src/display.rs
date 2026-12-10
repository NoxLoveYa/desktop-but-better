//! The display item's logic that is not drawing (`docs/display-item.md`): the state of a mode change from the click to the
//! answer ([`Pending`]), what the popover and the confirmation popup reach of the app, and the display service's life.
//!
//! The item itself has no state (`Glyph::Brightness` never changes), so most of this is the seam the popover
//! (`popover::display`, WP7a) plugs into. Everything here runs on the UI thread; the statics are for the popovers and
//! popups, which cannot reach `App` (their procedures run inside a handler that has it borrowed).
//!
//! # What the popover and the confirmation use
//!
//! * [`send`] a job to the control worker (the worker is started on the first call, and again after its idle exit);
//!   [`notify`] is the `Notify` the DDC workers and `Panel` take. Both end in `msgs::WM_APP_DISPLAY`, which the app
//!   answers with `App::on_display`: it hands the outcomes (`Validated`, `Hdr`) over through [`take_outcomes`], then
//!   calls `popup::content_changed`, so the open popover's `external_changed` runs.
//! * [`request_mode`] for a mode row: one change at a time (`Refused::Busy`), then `Job::Topology`. [`pending`] says
//!   whether a change waits for its answer (the rows are disabled); [`take_mode_error`] is the one-time message under the
//!   mode block after an `Applied` error.
//! * The confirmation popup answers with `msgs::post_confirm(Confirm::Keep | Revert | Dismissed(token))` and reads its
//!   token with [`confirm_token`] when it is made and the deadline with [`revert_deadline`].
//! * [`item_on`]: `top_bar.display`; a popover closes in `external_changed` when it is off.

mod pending;

pub use pending::{Applied, Pending, QuitStep, Refused, Stage};

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use dbb_win::display::topology::{self, Outcome, Win32Error};
use dbb_win::display::{ddc, Job, Notify, Topology};

use crate::monitors::MonitorDesc;
use crate::msgs;

/// How long the user has to keep a new mode (`docs/display-item.md` 6.3, owner decision D3).
pub const REVERT_MS: u32 = 15_000;
/// The pin id of the confirmation popup (`Request::DisplayConfirm`), for `popup::close_pinned`.
pub const CONFIRM_ID: &str = "display-confirm";

/// `top_bar.display`, set by the app; read by an open popover (it closes when it is off).
static ITEM_ON: AtomicBool = AtomicBool::new(true);
static STATE: Mutex<Pending> = Mutex::new(Pending::new());
/// The number of the confirmation popup that is current: a popup made before it closed without being asked to.
static CONFIRM_TOKEN: AtomicU64 = AtomicU64::new(0);
/// The popover's snapshot is out of date (`mark_snapshot_stale`).
static SNAPSHOT_STALE: AtomicBool = AtomicBool::new(false);
/// `Validated` and `Hdr` outcomes the app took from the worker for the popover.
static OUTCOMES: Mutex<Vec<Outcome>> = Mutex::new(Vec::new());
static MODE_ERROR: Mutex<Option<(ModeFailure, Win32Error)>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The confirmation popup is pinned (the user clicked outside it once and the app opened it again, `App::on_confirm`).
static CONFIRM_PINNED: AtomicBool = AtomicBool::new(false);

/// The bar shows the display item (`top_bar.display`).
pub fn item_on() -> bool {
    ITEM_ON.load(Ordering::Acquire)
}

pub fn set_item_on(on: bool) {
    ITEM_ON.store(on, Ordering::Release);
}

/// Whether the control worker and the DDC workers may run: the item is on, or a mode change still needs the worker
/// (its revert beats the setting).
pub fn service_wanted(item_on: bool, busy: bool) -> bool {
    item_on || busy
}

/// [`service_wanted`] now: nothing may be sent to the workers when it is `false` (a job would start the control worker
/// again, which the app has just stopped).
pub fn service_running() -> bool {
    service_wanted(item_on(), pending().busy())
}

/// Stops the control worker and every DDC worker. Neither is waited for (a hung call must not hold the UI thread).
pub fn stop() {
    topology::stop();
    ddc::stop_all();
}

pub(crate) fn confirm_pinned() -> bool {
    CONFIRM_PINNED.load(Ordering::Acquire)
}

pub(crate) fn set_confirm_pinned(pinned: bool) {
    CONFIRM_PINNED.store(pinned, Ordering::Release);
}

/// The point the confirmation popup is made for: the centre of the primary monitor (else the first one). The popup centres
/// itself in the work area of the monitor that holds it.
pub(crate) fn confirm_point(monitors: &[MonitorDesc]) -> Option<(i32, i32)> {
    let m = monitors.iter().find(|m| m.primary).or(monitors.first())?;
    Some((
        (m.rect.left + m.rect.right) / 2,
        (m.rect.top + m.rect.bottom) / 2,
    ))
}

/// What the quit path does with an outcome while it waits for the screens to come back: it moves the state and opens
/// nothing (no confirmation, no popover is wanted any more). The outcomes of the popover (`Validated`, `Hdr`) are dropped.
pub(crate) fn settle(state: &mut Pending, outcome: &Outcome, now: Instant) {
    match *outcome {
        Outcome::Applied { mode, result } => {
            let wait = std::time::Duration::from_millis(u64::from(REVERT_MS));
            state.applied(mode, result.is_ok(), now, wait);
        }
        Outcome::Reverted(_) => state.reverted(),
        Outcome::Validated(_) | Outcome::Hdr { .. } => {}
    }
}

/// The function the workers call after they changed what the UI reads: it posts `WM_APP_DISPLAY`.
pub fn notify() -> Notify {
    Arc::new(msgs::post_display)
}

/// The function a colour event (HDR, SDR white level or panel brightness changed elsewhere) calls: the popover's snapshot
/// is out of date, then as [`notify`].
pub fn colour_notify() -> Notify {
    Arc::new(|| {
        mark_snapshot_stale();
        msgs::post_display();
    })
}

/// What the popover's snapshot holds (the displays, their HDR state, the mode) may have changed: a display change, a colour
/// event or an HDR outcome. The popover takes a new snapshot at its next read ([`take_snapshot_stale`]); a brightness
/// notification does not call for one.
pub fn mark_snapshot_stale() {
    SNAPSHOT_STALE.store(true, Ordering::Release);
}

/// `true` once after [`mark_snapshot_stale`].
pub fn take_snapshot_stale() -> bool {
    SNAPSHOT_STALE.swap(false, Ordering::AcqRel)
}

/// Sends `job` to the control worker, starting it first when it does not run. `false` when no worker could be made.
pub fn send(job: Job) -> bool {
    if let Err(e) = topology::start(msgs::post_display) {
        log::warn!("display: {e}");
        return false;
    }
    topology::send(job)
}

/// The state of the mode change in progress, as it is now.
pub fn pending() -> Pending {
    *lock(&STATE)
}

pub(crate) fn with_pending<R>(f: impl FnOnce(&mut Pending) -> R) -> R {
    f(&mut lock(&STATE))
}

/// A mode row was picked: `Job::Topology(mode)` goes to the worker when no other change is in progress.
pub fn request_mode(mode: Topology) -> Result<(), Refused> {
    let mut state = lock(&STATE);
    state.request(mode)?;
    if send(Job::Topology(mode)) {
        return Ok(());
    }
    state.not_sent();
    Err(Refused::Unavailable)
}

/// When the pending change is reverted if the user does not answer; `None` when none waits.
pub fn revert_deadline() -> Option<Instant> {
    lock(&STATE).deadline()
}

/// The number the confirmation popup that is made now carries (`msgs::Confirm::Dismissed`).
pub fn confirm_token() -> u64 {
    CONFIRM_TOKEN.load(Ordering::Acquire)
}

/// A new confirmation popup is made: the earlier one's close no longer counts as a dismissal.
pub(crate) fn next_confirm_token() -> u64 {
    CONFIRM_TOKEN.fetch_add(1, Ordering::AcqRel) + 1
}

/// Keeps an outcome for the popover to take (the app took it from the worker).
pub(crate) fn stash(outcome: Outcome) {
    lock(&OUTCOMES).push(outcome);
}

/// The `Validated` and `Hdr` outcomes since the last call, oldest first.
pub fn take_outcomes() -> Vec<Outcome> {
    std::mem::take(&mut *lock(&OUTCOMES))
}

pub(crate) fn set_mode_error(failure: ModeFailure, error: Win32Error) {
    *lock(&MODE_ERROR) = Some((failure, error));
}

/// What went wrong with a mode change, and why, once: the popover shows "Windows could not switch to Extend (error
/// 1610)" or "Windows could not restore the previous display mode (error 1610)".
pub fn take_mode_error() -> Option<(ModeFailure, Win32Error)> {
    lock(&MODE_ERROR).take()
}

/// A mode change that did not work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeFailure {
    /// Windows refused the mode: nothing changed.
    Switch(Topology),
    /// The old mode could not be put back (neither the saved configuration nor the mode itself): the new one stays.
    Revert,
}

#[cfg(test)]
mod tests;
