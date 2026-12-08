//! The automatic update of the admin helper (docs/window-switching.md 2.8, "Setup and removal"). With `apps.admin_windows`
//! on, the shell reinstalls an outdated helper at its own start: the same elevated `--install` the settings toggle runs
//! ([`setup::request`]), one UAC prompt, on a worker thread of its own that waits for the answer without a time limit.
//!
//! * *When* ([`decide`]): the installed copy differs from the shipped one, the registration names another `dbb-shell.exe`,
//!   the Hello handshake says the protocol is not ours, or nothing is installed. [`START_DELAY`] after the start, so the
//!   prompt does not land in the middle of the sign-in.
//! * *Never over a game*: the prompt is shown on the secure desktop and would pull a fullscreen app out. The UI thread
//!   reports the fullscreen verdict it already makes at every foreground event ([`fullscreen_changed`]); the worker sleeps
//!   on a condition variable until no fullscreen app is in front. No polling, no timer.
//! * *One prompt per version* ([`declined`]): a cancelled prompt or a failed run is recorded with the hash of the helper
//!   file next to the shell; nothing asks again until that file changes. The settings toggle stays the manual path.
//! * *One request at a time*: [`setup::request`] holds a named mutex, so the settings window and this worker never run two
//!   elevated installs together.
//!
//! No `SetForegroundWindow` and no `AllowSetForegroundWindow`: Windows shows its own prompt. One `info` line per decision.

mod decide;
mod declined;

use std::{
    path::{Path, PathBuf},
    sync::{Condvar, Mutex, Once},
    time::Duration,
};

use dbb_admin_helper::{
    fsid::same_image,
    setup::{self, RequestError},
};

use self::{
    decide::{decide, Decision, Facts, Reason},
    declined::{Declined, Hash},
};
use super::{state, worker, HelperState};
use crate::sha256::sha256;

/// How long after the start the first check waits: the sign-in is busy, and a prompt in the middle of it is easy to miss.
const START_DELAY: Duration = Duration::from_secs(10);

/// Whether a fullscreen app is in front on some monitor, and the worker's wait for it to leave.
static FULLSCREEN: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

static STARTED: Once = Once::new();

/// A fullscreen verdict of the UI thread (every foreground event): `on` when some monitor has a fullscreen app. Takes a
/// lock for an instant and wakes the worker only when the answer changed.
pub fn fullscreen_changed(on: bool) {
    let Ok(mut now) = FULLSCREEN.0.lock() else {
        return;
    };
    if *now != on {
        *now = on;
        FULLSCREEN.1.notify_all();
    }
}

/// Starts the check on a thread of its own, once per run. Returns at once.
pub fn start() {
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new()
            .name("dbb-admin-update".into())
            .spawn(run);
        if let Err(e) = spawned {
            log::error!("admin helper update thread: {e}");
        }
    });
}

/// The helper file that ships next to this program.
fn shipped_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe()
        .ok()?
        .with_file_name(dbb_admin_helper::names::HELPER_EXE);
    exe.is_file().then_some(exe)
}

/// Reads what the decision needs from the disk and the app (several file reads: never on the UI thread).
fn gather(shipped: &Path, fullscreen: bool) -> Facts {
    let found = setup::inspect(shipped);
    let running = std::env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().into_owned());
    let client_matches = found
        .registration
        .as_ref()
        .zip(running.as_deref())
        .map(|(reg, running)| same_image(&reg.client_image, running));
    Facts {
        installed: found.registration.is_some() && found.installed,
        bytes_equal: found.same,
        client_matches,
        protocol_current: state::state() != HelperState::OutOfDate,
        shipped: std::fs::read(shipped).ok().map(|b| sha256(&b)),
        declined: declined::load().map(|d| d.hash),
        fullscreen,
    }
}

/// Whether a fullscreen app is in front now.
fn fullscreen_now() -> bool {
    FULLSCREEN.0.lock().map(|g| *g).unwrap_or(false)
}

/// Blocks until no fullscreen app is in front.
fn wait_for_no_fullscreen() {
    if let Ok(g) = FULLSCREEN.0.lock() {
        drop(FULLSCREEN.1.wait_while(g, |on| *on));
    }
}

fn run() {
    std::thread::sleep(START_DELAY);
    let Some(shipped) = shipped_exe() else {
        log::info!("admin helper update: dbb-admin-helper.exe is not next to dbb-shell.exe; nothing to install");
        return;
    };
    let mut waiting = false;
    loop {
        // Off by now (the user switched it off in the first seconds, or while waiting): nothing to keep up to date.
        if !worker::enabled() {
            return;
        }
        let facts = gather(&shipped, fullscreen_now());
        match decide(&facts) {
            Decision::Nothing => return,
            Decision::Declined(reason) => {
                log::info!(
                    "admin helper update: needed ({}); turned down for this version already: not asking again",
                    reason.label()
                );
                return;
            }
            Decision::Wait(reason) => {
                if !waiting {
                    log::info!(
                        "admin helper update: needed ({}); a fullscreen app is in front: waiting until it leaves",
                        reason.label()
                    );
                    waiting = true;
                }
                wait_for_no_fullscreen();
            }
            Decision::Prompt(reason) => {
                if let Some(hash) = facts.shipped {
                    install(&shipped, reason, hash);
                }
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests;

/// The elevated install, the same one the settings toggle starts, and what follows from its end.
fn install(shipped: &Path, reason: Reason, hash: Hash) {
    log::info!(
        "admin helper update: needed ({}); showing the administrator prompt",
        reason.label()
    );
    match setup::request(shipped, true) {
        Ok(()) => {
            log::info!("admin helper update: installed; connecting to the new helper");
            declined::clear();
            worker::reconnect();
        }
        Err(RequestError::Busy) => log::info!(
            "admin helper update: another request for the helper is running (the settings window); skipped this run"
        ),
        Err(e) => {
            log::info!("admin helper update: declined ({e}); not asking again for this version");
            declined::save(&Declined {
                hash,
                reason: e.to_string(),
            });
        }
    }
}
