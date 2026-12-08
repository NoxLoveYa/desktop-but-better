//! The automatic update of the admin helper (docs/window-switching.md 2.8, "Setup and removal"). With `apps.admin_windows`
//! on, the shell reinstalls an outdated helper at its own start: the same elevated `--install` the settings toggle runs
//! ([`setup::claim`] and [`setup::Claim::request`]), one UAC prompt, on a worker thread of its own that waits for the answer
//! without a time limit.
//!
//! * *When* ([`decide`]): the installed copy differs from the shipped one, the registration names another `dbb-shell.exe`,
//!   the Hello handshake says the protocol is not ours (and the copy is not the shipped file, which a reinstall cannot
//!   change), or nothing is installed. [`START_DELAY`] after the start, so the prompt does not land in the middle of the
//!   sign-in, and after the handshake of the start has ended (at most [`HANDSHAKE_WAIT`]).
//! * *Never over a game*: the prompt is shown on the secure desktop and would pull a fullscreen app out. The UI thread
//!   reports the fullscreen verdict it already makes at every foreground event ([`fullscreen_changed`]); the worker sleeps
//!   on a condition variable until a verdict says no fullscreen app is in front (no verdict yet counts as fullscreen). No
//!   polling, no timer.
//! * *One prompt per version* ([`declined`]): a cancelled prompt or a failed run, after the approval too, is recorded with
//!   the hash of the helper file next to the shell; nothing asks again until that file changes. The settings toggle stays
//!   the manual path.
//! * *One request at a time*: the worker claims the request ([`setup::claim`]) like the settings window, looks at the
//!   facts and the setting once more while it holds the claim, and only then starts the prompt. The elevated run is
//!   serialised on its side as well.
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
    setup::{self, Claim, Found, RequestError},
};

use self::{
    decide::{decide, reason, shipped_is_stale, Decision, Facts, Reason},
    declined::{Declined, Hash},
};
use super::{state, worker, HelperState};
use crate::sha256::sha256;

/// How long after the start the first check waits: the sign-in is busy, and a prompt in the middle of it is easy to miss.
const START_DELAY: Duration = Duration::from_secs(10);

/// How long the check waits for the handshake of the start to end (the helper is `Starting` until it has): the protocol
/// cause needs its answer. The connect itself is bounded at 6 s, so this is only a backstop.
const HANDSHAKE_WAIT: Duration = Duration::from_secs(15);

/// The last fullscreen verdict of the UI thread (`None`: none yet), and the worker's wait for it to say "not fullscreen".
static FULLSCREEN: (Mutex<Option<bool>>, Condvar) = (Mutex::new(None), Condvar::new());

static STARTED: Once = Once::new();

/// A fullscreen verdict of the UI thread (every foreground event): `on` when some monitor has a fullscreen app. Takes a
/// lock for an instant and wakes the worker only when the answer changed.
pub fn fullscreen_changed(on: bool) {
    let Ok(mut now) = FULLSCREEN.0.lock() else {
        return;
    };
    if *now != Some(on) {
        *now = Some(on);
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

/// The facts the files and the app give, without the hashes. Pure: `running` is this program's path.
fn facts_from(
    found: &Found,
    running: Option<&str>,
    protocol_current: bool,
    fullscreen: bool,
) -> Facts {
    let client_matches = found
        .registration
        .as_ref()
        .zip(running)
        .map(|(reg, running)| same_image(&reg.client_image, running));
    Facts {
        installed: found.registration.is_some() && found.installed,
        bytes_equal: found.same,
        client_matches,
        protocol_current,
        shipped: None,
        declined: None,
        fullscreen,
    }
}

/// Reads what the decision needs from the disk and the app (several file reads: never on the UI thread). The helper file
/// is hashed, and the record of a refusal read, only when there is a reason to install.
fn gather(shipped: &Path, fullscreen: bool) -> Facts {
    let found = setup::inspect(shipped);
    let running = std::env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().into_owned());
    let protocol_current = state::state() != HelperState::OutOfDate;
    let mut facts = facts_from(&found, running.as_deref(), protocol_current, fullscreen);
    if reason(&facts).is_some() {
        facts.shipped = std::fs::read(shipped).ok().map(|b| sha256(&b));
        facts.declined = declined::load().map(|d| d.hash);
    }
    facts
}

/// Whether a fullscreen app may be in front now: it is, or no verdict has been made yet (the bars are still starting).
fn fullscreen_now() -> bool {
    FULLSCREEN
        .0
        .lock()
        .map(|g| *g != Some(false))
        .unwrap_or(true)
}

/// Blocks until a verdict says no fullscreen app is in front.
fn wait_for_no_fullscreen() {
    if let Ok(g) = FULLSCREEN.0.lock() {
        drop(
            FULLSCREEN
                .1
                .wait_while(g, |verdict| *verdict != Some(false)),
        );
    }
}

fn run() {
    std::thread::sleep(START_DELAY);
    let Some(shipped) = shipped_exe() else {
        log::info!("admin helper update: dbb-admin-helper.exe is not next to dbb-shell.exe; nothing to install");
        return;
    };
    // The protocol cause reads the handshake of this start: wait for it to end (an event of the state, not a poll).
    if state::wait_while_starting(HANDSHAKE_WAIT) == HelperState::Starting {
        log::info!("admin helper update: the helper was still starting after {} s; deciding without its handshake", HANDSHAKE_WAIT.as_secs());
    }
    let mut waiting = false;
    loop {
        // Off by now (the user switched it off in the first seconds, or while waiting): nothing to keep up to date. Checked
        // at every wake: the start delay, the end of a wait and each pass here.
        if !worker::enabled() {
            return;
        }
        let facts = gather(&shipped, fullscreen_now());
        match decide(&facts) {
            Decision::Nothing => {
                if shipped_is_stale(&facts) {
                    log::warn!("admin helper update: the helper next to dbb-shell.exe is itself out of date (another protocol than this program): a reinstall cannot fix it; rebuild or reinstall dbb");
                }
                return;
            }
            Decision::Declined(why) => {
                log::info!(
                    "admin helper update: needed ({}); turned down for this version already: not asking again",
                    why.label()
                );
                return;
            }
            Decision::Wait(why) => {
                if !waiting {
                    log::info!(
                        "admin helper update: needed ({}); a fullscreen app is in front: waiting until it leaves",
                        why.label()
                    );
                    waiting = true;
                }
                wait_for_no_fullscreen();
            }
            Decision::Prompt(_) => {
                if claim_and_install(&shipped) {
                    return;
                }
            }
        }
    }
}

/// Claims the request, looks at the setting and the facts once more (the settings window may have removed the helper, or a
/// game may have come in front, while the claim was taken), and installs when the answer is still "prompt". `false`: the
/// answer is "wait" now; the caller decides afresh.
fn claim_and_install(shipped: &Path) -> bool {
    let claim = match setup::claim() {
        Ok(claim) => claim,
        Err(RequestError::Busy) => {
            log::info!("admin helper update: another request for the helper is in its prompt (the settings window); skipped this run");
            return true;
        }
        Err(e) => {
            log::info!("admin helper update: could not claim the request ({e}); skipped this run");
            return true;
        }
    };
    if !worker::enabled() {
        return true;
    }
    let facts = gather(shipped, fullscreen_now());
    match (decide(&facts), facts.shipped) {
        (Decision::Prompt(why), Some(hash)) => install(claim, shipped, why, hash),
        (Decision::Wait(_), _) => return false,
        (other, _) => {
            log::info!("admin helper update: after the claim: {other:?}; nothing to install")
        }
    }
    true
}

/// What the end of the elevated install leads to.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// Installed and the helper is as it should be: forget an earlier refusal.
    Clear,
    /// Another request holds the claim: nothing was started, nothing is recorded.
    Skip,
    /// Turned down for this helper file: record it with this reason, ask again only for another file.
    Decline(String),
}

/// What follows from the result of the elevated install. A cancel, a failure (before or after the approval), a setup lock
/// another program holds ([`RequestError::SetupBusy`]: a squatted name would prompt at every start) and a helper that still
/// speaks another protocol after a reinstall for that cause (`after`: the state once the new helper was connected) are
/// recorded; only the plain [`RequestError::Busy`] is not. Pure.
fn outcome(result: &Result<(), RequestError>, reason: Reason, after: HelperState) -> Outcome {
    match result {
        Ok(()) if reason == Reason::OtherProtocol && after == HelperState::OutOfDate => {
            Outcome::Decline("the helper still speaks another protocol after the reinstall".into())
        }
        Ok(()) => Outcome::Clear,
        Err(RequestError::Busy) => Outcome::Skip,
        Err(e) => Outcome::Decline(e.to_string()),
    }
}

/// The elevated install, the same one the settings toggle starts, and what follows from its end ([`outcome`]).
fn install(claim: Claim, shipped: &Path, reason: Reason, hash: Hash) {
    log::info!(
        "admin helper update: needed ({}); showing the administrator prompt",
        reason.label()
    );
    let result = claim.request(shipped, true);
    let mut after = state::state();
    if result.is_ok() {
        log::info!("admin helper update: installed; connecting to the new helper");
        worker::reconnect();
        // The protocol cause reads the handshake of the new helper.
        after = state::wait_while_starting(HANDSHAKE_WAIT);
    }
    match outcome(&result, reason, after) {
        Outcome::Clear => declined::clear(),
        Outcome::Skip => log::info!(
            "admin helper update: another request for the helper is in its prompt; skipped this run"
        ),
        Outcome::Decline(why) => {
            log::info!("admin helper update: declined ({why}); not asking again for this version");
            declined::save(&Declined { hash, reason: why });
        }
    }
}

#[cfg(test)]
mod tests;
