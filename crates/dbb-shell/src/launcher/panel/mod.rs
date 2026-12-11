//! The Start launcher's panel (`docs/start-launcher.md` 8, 11.5 L15): the `popup::Content` that drives the pure
//! `Session` (L14) with the data of the `Launcher` core (L11), paints with dbb's glass and handles input, menus, motion
//! and the drag of a pin.
//!
//! ```text
//! content.rs   Panel                    the Content: plan, paint, the host's questions
//! events.rs    input → session calls    keys, text, mouse, wheel, timer, frames, the launcher's data
//! outcome.rs   Outcome → what happens   intents to the launcher, timer, close, caret blink
//! start.rs     session_for              the session of one open (refusal, double-click time)
//! link.rs      Work, Data, drain        the line to the Launcher (the panel never touches app state)
//! wake.rs      Wake                     the popup's one timer, shared by the session and the caret
//! motion.rs    Motion                   open 140 ms / close 90 ms (and the run out of and into another monitor)
//! follow.rs    Panel::follow            the panel follows the cursor to another monitor, keeping its session
//! drag.rs      Drag                     reordering the pinned tiles
//! fieldview.rs                          scrolling a long query, UTF-16 to bytes, initials
//! texts.rs     Texts                    the text rasters of an open (256, least recent dropped)
//! geo.rs       plan_of                  the window: one rectangle for the whole open
//! paint/, menus.rs                      the drawing; ports.rs: the system calls behind function pointers
//! ```
//!
//! # How the app uses it (`Launcher`'s forwarding methods)
//!
//! * `open` / `toggle` run what the last panel left (`sync`), build the session, `panel_opened`, and call `popup::open`;
//!   `toggle` closes an open panel.
//! * The panel is a popup content, so it never calls the launcher from its window procedure. It leaves its work in the
//!   [`link`] and posts `WM_APP_LAUNCHER_DATA`; the app's handler of that message calls `Launcher::on_data`, then
//!   `Launcher::sync_panel` (runs the work in order, hands the newest data and a waiting paste to the open panel), then
//!   `take_requests`.
//! * Opening an item: the panel allows the foreground (`apps::launch::allow_foreground`, on the UI thread) and closes with
//!   `gives_foreground() == true`; its intents run on the app's next turn, where the launch thread starts them.

mod content;
mod drag;
mod events;
mod fieldview;
mod follow;
mod geo;
mod link;
mod menus;
mod motion;
mod outcome;
mod paint;
mod ports;
mod start;
mod texts;
mod wake;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod testutil;

use dbb_config::Settings;
use dbb_launcher::layout::RectI;
use dbb_win::backdrop::Rect;
use windows::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};

use super::Launcher;
use crate::popup::{self, screen};
use content::{Panel, Parts};
use link::Data;
use paint::{IconSource, Painter, SharedIcons};
use ports::Ports;
use texts::Texts;

pub(super) fn is_open() -> bool {
    link::is_open()
}

/// Opens the panel on the monitor `at` (the cursor's when `None`). Nothing happens when it is open. `seq`: the open
/// number the keyboard hook gave (`decode_launcher`), for the type-ahead; `None` for an open the hook did not make.
pub(super) fn open(
    l: &mut Launcher,
    ctx: &popup::Context<'_>,
    settings: &Settings,
    at: Option<Rect>,
    seq: Option<u32>,
) -> Result<(), String> {
    let mut show = |content: Box<dyn popup::Content>| popup::open(ctx, content);
    let env = Env {
        work_area_at: screen::work_area_at,
        ports: Ports::system,
        icons: || Box::new(SharedIcons(crate::apps::icons::shared())),
        show: &mut show,
    };
    let opened = open_now(l, settings, at, seq, env);
    // No panel took the keys the hook held back for it: they go to the window they were meant for.
    if let (Err(_), Some(seq)) = (&opened, seq) {
        crate::switcher::hook::flush_typeahead(seq, false);
    }
    opened
}

/// What an open asks of the system: the monitor, the ports, the icons and the popup itself (a window and a composition
/// host). A test gives its own, so it can drive the real [`open_now`].
struct Env<'a> {
    work_area_at: fn(i32, i32) -> Option<(Rect, u32)>,
    ports: fn() -> Ports,
    icons: fn() -> Box<dyn IconSource>,
    show: &'a mut dyn FnMut(Box<dyn popup::Content>) -> Result<(), String>,
}

/// [`open`] without the type-ahead's end: the panel's own `foreground_result` flushes it when it shows.
fn open_now(
    l: &mut Launcher,
    settings: &Settings,
    at: Option<Rect>,
    seq: Option<u32>,
    env: Env<'_>,
) -> Result<(), String> {
    if link::is_open() {
        return Ok(());
    }
    // What the panel before this open left (its `Closed` among it) runs first, as it ran in its own open: when it
    // waits for the app's turn it would run after `panel_opened` below, and close the panel this open is making.
    sync(l);
    let (x, y) = start::point(at, cursor);
    let (work, dpi) = (env.work_area_at)(x, y).ok_or("the monitor is unknown")?;
    let work = RectI::new(work.left, work.top, work.right, work.bottom);
    // First: it marks a refusal as shown, and the lists below are as the panel's session sees them.
    l.panel_opened();
    let ports = (env.ports)();
    let panel_open = ports.panel_open;
    let data = Data::of(l);
    let run_failure = l.take_run_failure();
    let src = start::Source {
        data: data.clone(),
        usage: l.usage(),
        dock_keys: start::dock_keys(settings),
        refusal: l.refusal(),
        run_failure,
        work,
        dpi,
    };
    let (session, needs) = start::session_for(&src, &ports);
    // The reads the session's first query asked for (the run mode's program names, for a failed run's `>line`).
    for intent in needs {
        l.execute(intent);
    }
    let animate = settings.motion.animations && (ports.client_animations)();
    let panel = Panel::new(Parts {
        session,
        data: data.clone(),
        work,
        dpi,
        ports,
        icons: (env.icons)(),
        painter: Painter::new(Texts::new()),
        seq,
        animate,
    });
    link::baseline(data);
    link::set_open(true);
    // Before the window: the first thing it does is take the foreground and flush the type-ahead into it.
    panel_open(true);
    let opened = (env.show)(Box::new(panel));
    if opened.is_err() {
        panel_open(false);
        link::set_open(false);
        l.panel_closed();
    } else {
        // The fullscreen rule reads the panel (and the cursor's monitor) on its next turn.
        super::summon::opened();
    }
    opened
}

/// The cursor's position (the monitor of an open with no monitor given).
fn cursor() -> (i32, i32) {
    let mut p = POINT::default();
    // SAFETY: the call writes through a pointer to a live local.
    let _ = unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

/// Closes the panel if it is open, and runs what it left for the launcher (`panel_closed` among it).
pub(super) fn close(l: &mut Launcher) {
    if link::is_open() {
        popup::dismiss();
    }
    sync(l);
}

/// [`close`] for a press on another program's window: the foreground is not given back to the window the user had.
pub(super) fn close_away(l: &mut Launcher) {
    if link::is_open() {
        popup::dismiss_away();
    }
    sync(l);
}

/// The cursor is at `at` (screen pixels): an open panel on another monitor follows it (`follow`). Nothing without an open
/// panel. Not from inside a message of a popup window: the app's handler calls it.
pub(super) fn follow_cursor(at: (i32, i32)) {
    if link::is_open() {
        link::request_follow(at);
        popup::content_changed();
    }
}

/// The app's turn after the panel posted `WM_APP_LAUNCHER_DATA` (or after any change of the launcher's data): runs the
/// work the panel left, in order; the requests it gave back wait in `Launcher::take_requests`. An open panel is handed
/// the launcher's data when it differs from what it has.
pub(super) fn sync(l: &mut Launcher) {
    sync_with(l, popup::content_changed);
}

/// [`sync`] with the way the popup is told (`notify`: `popup::content_changed`, which reaches `external_changed`). The
/// open panel is told when the launcher's data differs from what it has or a paste of this open waits.
fn sync_with(l: &mut Launcher, notify: fn()) {
    let work = link::take_work();
    let requests = link::drain(l, work);
    l.requests.extend(requests);
    // Taken whether or not a panel is open: a failure of a closed panel's kill mode is of no use to the next one.
    let failures = failures_of(l);
    if link::is_open() {
        link::push_failures(failures);
        let data = link::publish(Data::of(l));
        if link::paste_ready() || link::failures_ready() || data {
            notify();
        }
    }
}

/// The kill mode's failures since the last call, as `(row key, note text)`.
fn failures_of(l: &mut Launcher) -> Vec<(String, String)> {
    l.take_failures()
        .iter()
        .map(|f| (f.key().to_owned(), f.text()))
        .collect()
}
