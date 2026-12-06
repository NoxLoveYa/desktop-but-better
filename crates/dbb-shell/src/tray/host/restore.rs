//! The icons of the last run that did not come back by themselves (docs/shell-design.md 6.5).
//!
//! An app that does not answer `TaskbarCreated` (Spotify) never adds its icon again after the host restarts, but explorer still
//! holds it, because every call is forwarded to explorer. When the start's re-add window is over ([`run_pending`], called by
//! `settle` once per start), each icon of the saved list (`tray-icons.json`) that is not held now is put back when **all** of
//! these hold:
//!
//! 1. the table has no icon with its key or its window and id, and its key is not in the deleted block (the app added it
//!    again, or deleted it, meanwhile);
//! 2. its window still exists, belongs to the saved process, and that process runs the saved executable (the handle or the
//!    pid may belong to another program now);
//! 3. explorer holds it: a `NIM_MODIFY` that carries no data ([`probe_payload`]) is forwarded to explorer's tray window and
//!    must be answered `TRUE`. (The same assumption as for an adopted update: explorer says `FALSE` for an icon it does not
//!    hold.) Explorer not answering at all ends the questions: the rest are not asked, so a stalled explorer costs one
//!    wait, not one per icon.
//!
//! **One icon per step.** The pass is a [`Pass`] in the host's state: one saved icon is looked at per step (the first at once,
//! the others by `TIMER_RESTORE`), so the messages posted to the window (a process that ended) and the stop request are
//! handled between two probes, and the pass has an overall budget ([`BUDGET_MS`], from its start): past it the icons not looked
//! at wait for the next start.
//!
//! **What leaves the file.** Until the pass decides an entry it stays in what is written (`model::carry`). Only a definite
//! answer removes it: explorer said `FALSE`, the window is gone or is another process's or program's, or the icon is held
//! already or was deleted by its app. An entry whose probe got no answer, one that was not asked (a silent explorer, the
//! budget), and one with no room in the table stay for the next start.
//!
//! An icon put back enters the table like an adopted one (its saved callback, version, tip and picture), its process is
//! waited on, and the process is told `TaskbarCreated` once (`forward::tell_once`): an app that does answer adds the icon
//! again, which merges into the held one. The pass runs once per start and never after an explorer restart.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::time::{Duration, Instant};

use dbb_win::tray::policy;
use dbb_win::tray::saved::{probe_payload, SavedIcon, SavedSet};
use dbb_win::tray::table::Outcome;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::{IsWindow, SetTimer};

use super::forward::{forward, tell_once, Payload};
use super::messages::watch_process;
use super::{hwnd_of, pid_of, with_state, DW_DATA_TRAY, TIMER_RESTORE};
use crate::tray::model::Image;

/// The pass stops probing this long after its start (a slow explorer must not hold the thread for long: icons are asked one
/// by one, each wait up to `FORWARD_TIMEOUT_MS`).
const BUDGET_MS: u64 = 3000;
/// Time between two steps (the system's timer resolution is about this).
const STEP_GAP_MS: u32 = 10;

/// Tests: the budget, in milliseconds.
#[cfg(test)]
pub(super) static TEST_BUDGET_MS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(BUDGET_MS);

#[cfg(not(test))]
fn budget() -> Duration {
    Duration::from_millis(BUDGET_MS)
}

#[cfg(test)]
fn budget() -> Duration {
    Duration::from_millis(TEST_BUDGET_MS.load(std::sync::atomic::Ordering::SeqCst))
}

/// Why an icon of the list was not put back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Skipped {
    /// Held already, or deleted by its app lately.
    Held,
    /// Its window, its process or its executable is not the saved one any more.
    Gone,
    /// Explorer said it does not hold it.
    NotHeld,
    /// Not decided: explorer did not answer, was not asked, or the table has no room. The entry stays for the next start.
    Undecided,
}

impl Skipped {
    /// The entry leaves the saved file.
    pub(super) fn is_final(self) -> bool {
        self != Self::Undecided
    }
}

/// What a pass did, for the one line it writes.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Tally {
    restored: usize,
    held: usize,
    gone: usize,
    not_held: usize,
    undecided: usize,
}

impl Tally {
    pub(super) fn count(&mut self, r: Result<(), Skipped>) {
        match r {
            Ok(()) => self.restored += 1,
            Err(Skipped::Held) => self.held += 1,
            Err(Skipped::Gone) => self.gone += 1,
            Err(Skipped::NotHeld) => self.not_held += 1,
            Err(Skipped::Undecided) => self.undecided += 1,
        }
    }
}

/// What a step does next.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Next {
    /// Look at this icon (`bool`: explorer still answers).
    Probe(Box<SavedIcon>, bool),
    /// Nothing is left.
    Done,
    /// The budget is spent: what is left waits for the next start.
    OutOfTime,
}

/// The saved icons still to be looked at, and what the pass knows so far.
pub(super) struct Pass {
    left: VecDeque<SavedIcon>,
    total: usize,
    deadline: Instant,
    explorer_answers: bool,
    tally: Tally,
}

impl Pass {
    pub(super) fn new(saved: SavedSet, now: Instant, budget: Duration) -> Self {
        Self {
            total: saved.icons.len(),
            left: saved.icons.into(),
            deadline: now + budget,
            explorer_answers: true,
            tally: Tally::default(),
        }
    }

    /// The next step at `now` (pure: the pass's plan). An empty list is done before the clock is asked.
    pub(super) fn next(&mut self, now: Instant) -> Next {
        if self.left.is_empty() {
            return Next::Done;
        }
        if now >= self.deadline {
            return Next::OutOfTime;
        }
        let icon = self.left.pop_front().expect("not empty");
        Next::Probe(Box::new(icon), self.explorer_answers)
    }
}

/// Starts the pass, once: the list is taken, so a second call (the end of another re-add window) does nothing. Nothing is
/// done when there is no list (isolated host, no file, explorer restarted meanwhile). `true` when a pass runs now.
fn start() -> bool {
    with_state(|s| {
        let saved = s.restore.take()?;
        s.restore_pass = Some(Pass::new(saved, Instant::now(), budget()));
        Some(())
    })
    .flatten()
    .is_some()
}

/// The start's re-add window is over: the pass begins with its first icon, and the timer brings the others.
pub(super) fn run_pending() {
    if start() {
        step(true);
    }
}

/// `TIMER_RESTORE` fired: the next icon.
pub(super) fn on_timer() {
    step(true);
}

/// Tests: the whole pass at once, from the message handler.
#[cfg(test)]
pub(super) fn run_all() {
    if start() {
        while step(false) {}
    }
}

/// Tests: the first step only; the timer does the others.
#[cfg(test)]
pub(super) fn run_first() {
    if start() {
        step(true);
    }
}

/// One step: asks the pass what is next and does it. `chain`: arm the timer for the next one. `true` while the pass has more
/// to do (a step that ended it, or no pass, gives `false`).
fn step(chain: bool) -> bool {
    let now = Instant::now();
    let Some(next) = with_state(|s| s.restore_pass.as_mut().map(|p| p.next(now))).flatten() else {
        return false;
    };
    let (icon, mut answers) = match next {
        Next::Done => {
            finish("");
            return false;
        }
        Next::OutOfTime => {
            finish(", out of time");
            return false;
        }
        Next::Probe(icon, answers) => (icon, answers),
    };
    let r = put_back(&icon, &mut answers);
    if r.is_err_and(Skipped::is_final) {
        crate::tray::saved::forget_pending(&icon);
    }
    // A restart of explorer meanwhile (a message sent while the probe waited) ended the pass: nothing to carry on.
    let more = with_state(|s| {
        s.restore_pass.as_mut().map(|p| {
            p.explorer_answers = answers;
            p.tally.count(r);
            !p.left.is_empty()
        })
    })
    .flatten();
    match more {
        Some(true) if chain => arm_next(),
        Some(true) => true,
        Some(false) => {
            finish("");
            false
        }
        None => false,
    }
}

/// Arms the timer of the next step. `false` (and the pass ends, the rest waits for the next start) when no timer can be made.
fn arm_next() -> bool {
    let Some(ours) = with_state(|s| s.ours) else {
        return false;
    };
    // SAFETY: a one-shot timer on our own window (this thread), killed when it fires.
    if unsafe { SetTimer(Some(hwnd_of(ours)), TIMER_RESTORE, STEP_GAP_MS, None) } == 0 {
        finish(", no timer for the next step");
        return false;
    }
    true
}

/// The pass is over: it is dropped and its line is written. What it did not decide stays in the file for the next start.
fn finish(why: &str) {
    let Some(p) = with_state(|s| s.restore_pass.take()).flatten() else {
        return;
    };
    log::info!(
        "tray host: restored {} of {} saved icons ({} gone, {} not held by explorer, {} already held or deleted, {} kept for the next start{why})",
        p.tally.restored,
        p.total,
        p.tally.gone,
        p.tally.not_held,
        p.tally.held,
        p.tally.undecided + p.left.len()
    );
}

/// The checks, cheapest first, then the icon. `explorer_answers` goes `false` when explorer gave no answer to the probe.
fn put_back(s: &SavedIcon, explorer_answers: &mut bool) -> Result<(), Skipped> {
    if !crate::tray::saved::can_restore(s) {
        return Err(Skipped::Held);
    }
    if !same_program(s) {
        return Err(Skipped::Gone);
    }
    if !*explorer_answers {
        return Err(Skipped::Undecided);
    }
    match explorer_holds(s) {
        Some(true) => {}
        Some(false) => return Err(Skipped::NotHeld),
        None => {
            *explorer_answers = false;
            return Err(Skipped::Undecided);
        }
    }
    let image = s
        .picture
        .as_ref()
        .and_then(|p| with_state(|st| st.cache.intern(Image::new(p.w, p.h, p.rgba.clone()))));
    let applied = crate::tray::saved::restore_icon(s, image);
    match applied.outcome {
        Outcome::Added => {}
        Outcome::TableFull => return Err(Skipped::Undecided),
        _ => return Err(Skipped::Held),
    }
    if applied.changed {
        crate::msgs::post_tray();
    }
    watch_process(s.pid);
    log::info!(
        "tray host: icon restored from the saved list (pid {}, {}, uid {}, hwnd {:#x})",
        s.pid,
        s.exe,
        s.uid,
        s.hwnd
    );
    tell_once(s.pid, s.hwnd);
    Ok(())
}

/// The window exists, belongs to the saved process, and that process runs the saved executable (paths compared without case;
/// the saved path may be the lower-cased one of the model's identity).
fn same_program(s: &SavedIcon) -> bool {
    // SAFETY: `IsWindow` accepts any handle value.
    unsafe { IsWindow(Some(hwnd_of(s.hwnd))) }.as_bool()
        && pid_of(s.hwnd) == s.pid
        && crate::tray::exe_of_pid(s.pid)
            .is_some_and(|exe| exe.to_lowercase() == s.exe.to_lowercase())
}

/// Whether explorer holds the icon: the probe's reply (`None`: no explorer window, no answer in time, or too deep).
fn explorer_holds(s: &SavedIcon) -> Option<bool> {
    let bytes = probe_payload(s.hwnd, s.uid, s.guid);
    let cds = COPYDATASTRUCT {
        dwData: DW_DATA_TRAY,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as *mut c_void,
    };
    // `wParam` of a `WM_COPYDATA` is the sender's window, the icon's own as `Shell_NotifyIcon` sends it. `cds` and `bytes`
    // outlive the synchronous send.
    forward(
        policy::WM_COPYDATA,
        WPARAM(s.hwnd as usize),
        LPARAM(&cds as *const _ as isize),
        Payload::Tray,
    )
    .map(|r| r.0 != 0)
}
