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
//!    hold.) Explorer not answering at all ends the questions: the rest count as not held, so a stalled explorer costs one
//!    wait, not one per icon.
//!
//! An icon put back enters the table like an adopted one (its saved callback, version, tip and picture), its process is
//! waited on, and the process is told `TaskbarCreated` once (`forward::tell_once`): an app that does answer adds the icon
//! again, which merges into the held one. The pass runs once per start and never after an explorer restart.

use std::ffi::c_void;

use dbb_win::tray::policy;
use dbb_win::tray::saved::{probe_payload, SavedIcon};
use dbb_win::tray::table::Outcome;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::IsWindow;

use super::forward::{forward, tell_once, Payload};
use super::messages::watch_process;
use super::{hwnd_of, pid_of, with_state, DW_DATA_TRAY};
use crate::tray::model::Image;

/// Why an icon of the list was not put back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Skipped {
    /// Held already, or deleted by its app lately.
    Held,
    /// Its window, its process or its executable is not the saved one any more.
    Gone,
    /// Explorer does not hold it (or does not answer).
    NotHeld,
}

/// What a pass did, for the one line it writes.
#[derive(Debug, Default, PartialEq, Eq)]
struct Tally {
    restored: usize,
    held: usize,
    gone: usize,
    not_held: usize,
}

impl Tally {
    fn count(&mut self, r: Result<(), Skipped>) {
        match r {
            Ok(()) => self.restored += 1,
            Err(Skipped::Held) => self.held += 1,
            Err(Skipped::Gone) => self.gone += 1,
            Err(Skipped::NotHeld) => self.not_held += 1,
        }
    }
}

/// Puts back the saved icons, once: the list is taken, so a second call (the end of another re-add window) does nothing.
/// Nothing is done when there is no list (isolated host, no file, explorer restarted meanwhile). The file is written again
/// afterwards from what is held, so the icons that did not come back leave it.
pub(super) fn run_pending() {
    let Some(saved) = with_state(|s| s.restore.take()).flatten() else {
        return;
    };
    let mut tally = Tally::default();
    let mut explorer_answers = true;
    for icon in &saved.icons {
        tally.count(put_back(icon, &mut explorer_answers));
    }
    log::info!(
        "tray host: restored {} of {} saved icons ({} gone, {} not held by explorer, {} already held or deleted)",
        tally.restored,
        saved.icons.len(),
        tally.gone,
        tally.not_held,
        tally.held
    );
    crate::tray::saved::after_restore();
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
        return Err(Skipped::NotHeld);
    }
    match explorer_holds(s) {
        Some(true) => {}
        Some(false) => return Err(Skipped::NotHeld),
        None => {
            *explorer_answers = false;
            return Err(Skipped::NotHeld);
        }
    }
    let image = s
        .picture
        .as_ref()
        .and_then(|p| with_state(|st| st.cache.intern(Image::new(p.w, p.h, p.rgba.clone()))));
    let applied = crate::tray::saved::restore_icon(s, image);
    if applied.outcome != Outcome::Added {
        return Err(Skipped::Held);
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

/// The window exists, belongs to the saved process, and that process runs the saved executable (paths compared without case).
fn same_program(s: &SavedIcon) -> bool {
    // SAFETY: `IsWindow` accepts any handle value.
    unsafe { IsWindow(Some(hwnd_of(s.hwnd))) }.as_bool()
        && pid_of(s.hwnd) == s.pid
        && crate::tray::exe_of_pid(s.pid).is_some_and(|exe| exe.eq_ignore_ascii_case(&s.exe))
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
