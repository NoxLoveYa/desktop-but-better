//! The `TaskbarCreated` broadcast and the window after it.
//!
//! Apps re-add their icons through `Shell_NotifyIcon`, which looks the taskbar up with `FindWindow("Shell_TrayWnd")`: the
//! **first** window of that class in z-order. If explorer's hidden taskbar is above ours at that moment, the app's `NIM_ADD`
//! goes to explorer and never reaches us (the icon is in explorer's hidden tray only). So:
//!
//! 1. before every broadcast our window is put above explorer's and the lookup is checked ([`ensure_first`]);
//! 2. right after it the lookup is checked again, and one timer chain ([`on_timer`], [`SETTLE_CHECKS_MS`]) checks it for
//!    about two seconds, the time apps take to re-add: a check that finds explorer's window first raises ours and, within
//!    the budget of `RebroadcastGate::retry` (three per start), tells the apps again (`explorer::raise_if_needed`);
//! 3. when the window is over, the number of icons we hold is logged.

use windows::Win32::UI::WindowsAndMessaging::SetTimer;

use super::explorer::{broadcast_taskbar_created, first_tray, raise_if_needed, raise_to_top};
use super::steps::{needs_raise, SETTLE_CHECKS_MS};
use super::{hwnd_of, with_state, TIMER_SETTLE};

/// Raises made at most to get our window first before a broadcast (it is first after one raise unless explorer's window is
/// in a higher band or raises itself right back).
const PREPARE_TRIES: u32 = 3;

/// Puts `ours` above every other `Shell_TrayWnd` (up to [`PREPARE_TRIES`] raises, not rate-limited: this is the start of a
/// broadcast, not a reaction to an event). `true` when `FindWindow` returns it afterwards.
pub(super) fn ensure_first(ours: isize) -> bool {
    for _ in 0..PREPARE_TRIES {
        if !needs_raise(first_tray(), ours) {
            return true;
        }
        raise_to_top(ours);
    }
    let first = first_tray();
    if needs_raise(first, ours) {
        log::warn!(
            "tray host: {first:#x} is still found before our window {ours:#x} after {PREPARE_TRIES} raises"
        );
        return false;
    }
    true
}

/// Icons the host holds now (the visible ones whose window exists), for the log.
fn held() -> usize {
    crate::tray::visible_count()
}

/// Tells the other programs `TaskbarCreated` with our window first in z-order, then opens the watch of the re-add window.
/// The caller decided the broadcast is allowed (`RebroadcastGate::allow` or `retry`). `why` is for the log.
///
/// `retry`: a repeat inside the re-add window, which leaves out the processes that own an icon we hold (they are fine; telling
/// them again makes them delete and add their icons for nothing).
pub(super) fn broadcast(why: &str, retry: bool) {
    let Some((ours, skip)) = with_state(|s| (s.ours, s.skip.clone())) else {
        return;
    };
    let first_before = ensure_first(ours);
    let posted = broadcast_taskbar_created(&skip, ours, retry);
    let first_after = !needs_raise(first_tray(), ours);
    log::info!(
        "tray host: TaskbarCreated broadcast ({why}) {}; our window is the one FindWindow finds: before {first_before}, right after {first_after}; {} icons held so far",
        match posted {
            Some(p) => format!(
                "sent to {} windows (explorer's left out, {} raises between sends){}",
                p.windows,
                p.raises,
                p.refusal_text()
            ),
            None => "failed".to_owned(),
        },
        held()
    );
    // One-shot timer on our own window; a broadcast that comes while a chain runs starts it again (same timer id).
    with_state(|s| s.settle = Some(0));
    // SAFETY: a one-shot timer on our own window (this thread), killed when it fires.
    unsafe { SetTimer(Some(hwnd_of(ours)), TIMER_SETTLE, SETTLE_CHECKS_MS[0], None) };
}

/// `TIMER_SETTLE` fired: one z-order check of the re-add window, then the next one, or the end of the window.
pub(super) fn on_timer() {
    let Some(step) = with_state(|s| s.settle.take()).flatten() else {
        return;
    };
    // May broadcast again (`explorer::raise_if_needed`), which starts the window over.
    raise_if_needed();
    let Some((ours, restarted, retries)) =
        with_state(|s| (s.ours, s.settle.is_some(), s.gate.retries()))
    else {
        return;
    };
    if restarted {
        return;
    }
    match SETTLE_CHECKS_MS.get(step + 1) {
        Some(next) => {
            with_state(|s| s.settle = Some(step + 1));
            let gap = next - SETTLE_CHECKS_MS[step];
            // SAFETY: as in `broadcast`.
            unsafe { SetTimer(Some(hwnd_of(ours)), TIMER_SETTLE, gap, None) };
        }
        None => {
            log::info!(
                "tray host: broadcast settled after {} ms: {} icons held, {retries} rebroadcast(s) in this start",
                SETTLE_CHECKS_MS[step],
                held()
            );
            // Apps that did not answer `TaskbarCreated` are still in explorer's tray only: the saved icons are put back, once.
            super::restore::run_pending();
        }
    }
}
