//! The session of one open (`docs/start-launcher.md` 7, 8.3, 11.4 L14): what the launcher knows, the user's
//! double-click time, the viewport, the dock's pins, and the refusal of a power action that the panel shows.

use std::sync::Arc;

use dbb_config::Settings;
use dbb_launcher::intent::Intent;
use dbb_launcher::layout::RectI;
use dbb_launcher::session::{Refusal, Session};
use dbb_launcher::usage::Usage;
use dbb_win::backdrop::Rect;

use super::link::Data;
use super::ports::Ports;
use crate::launcher::pins::tile_of;
use crate::launcher::power::Refusal as Held;

/// What a session is built from.
pub(super) struct Source<'a> {
    pub data: Data,
    pub usage: &'a Usage,
    /// The catalog keys of the dock's pins (the context menu's dock row).
    pub dock_keys: Vec<String>,
    /// A refused power action the launcher holds for this open.
    pub refusal: Option<Held>,
    /// A run that failed: the line and the note the reopened panel shows (§3.2.4).
    pub run_failure: Option<(String, String)>,
    pub work: RectI,
    pub dpi: u32,
}

/// The catalog keys of `settings.dock.pinned`.
pub(super) fn dock_keys(settings: &Settings) -> Vec<String> {
    settings
        .dock
        .pinned
        .iter()
        .filter_map(tile_of)
        .map(|t| t.key)
        .collect()
}

/// The session for an open. The user's double-click time is told every time (the confirm delay of an armed row
/// follows it). A refusal because other users are signed in builds it through `with_refusal`: the "... anyway" row is
/// selected and **not** armed, so forcing takes two fresh actions of the user. Any other refusal (a scheduled shutdown)
/// offers no row; the session has no place for a notice, so it is logged and nothing is shown. The intents the build
/// made (the run mode's `Need(RunWords)` of a failed run's `>line`) come back with the session: the caller runs them.
pub(super) fn session_for(src: &Source<'_>, ports: &Ports) -> (Session, Vec<Intent>) {
    let d = &src.data;
    let mut session = Session::new(
        Arc::clone(&d.catalog),
        d.pins.clone(),
        d.recent.clone(),
        d.user.clone(),
        d.facts,
    );
    session.set_usage(src.usage);
    session.set_dock_keys(src.dock_keys.clone());
    session.set_viewport(src.work, src.dpi);
    session.set_double_click_ms((ports.double_click_ms)());
    // Before a refusal or a failed run: their rows and the query are made from what the session holds.
    give_command_data(&mut session, d);
    match &src.refusal {
        Some(r) if r.offers_anyway() => {
            let (with, _) = session.with_refusal(r.action, Refusal::OthersSignedIn, 0);
            session = with;
        }
        Some(r) => log::info!("launcher: {}", r.text),
        None => {}
    }
    let mut intents = Vec::new();
    if let Some((line, note)) = &src.run_failure {
        let (with, outcome) = session.with_run_failure(line, note.clone(), 0);
        session = with;
        intents = outcome.intents;
    }
    (session, intents)
}

/// The windows and the run words the launcher holds at the open. (No programs: the kill mode asks for a listing of its
/// own each time it is entered, and the launcher drops the one of the panel before.)
fn give_command_data(session: &mut Session, d: &Data) {
    if !d.windows.is_empty() {
        session.set_windows(d.windows.clone());
    }
    if let Some(words) = &d.run_words {
        session.set_run_words(Arc::clone(words));
    }
}

/// The screen point the panel opens on: the centre of the monitor `at`, else the cursor.
pub(super) fn point(at: Option<Rect>, cursor: impl FnOnce() -> (i32, i32)) -> (i32, i32) {
    match at {
        Some(r) => ((r.left + r.right) / 2, (r.top + r.bottom) / 2),
        None => cursor(),
    }
}

#[cfg(test)]
mod tests;
