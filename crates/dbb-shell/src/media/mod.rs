//! What is playing: the model the top bar's media item and the popover read (`docs/media-player.md`).
//!
//! The system's media sessions come from `dbb_win::media` (a worker that blocks until a player reports something). This
//! module is the UI thread's side of it:
//!
//! ```text
//! select.rs     the rule that picks the shown session (3): pick, newest playing, last played, system current;
//!               the grace of a session that left and of a title that went empty
//! timeline.rs   the extrapolated position, the popover's tick interval, m:ss text
//! source.rs     the app behind a session: name and icon (4.6)
//! volume.rs     the volume of that app, watched only while the popover is open (6.1) or a bar shows the slider (5.2a)
//! ```
//!
//! # Flow
//!
//! `dbb_win::media`'s worker posts `WM_APP_MEDIA` ([`crate::msgs::post_media`]) when a field the UI shows changed. The
//! app's handler calls [`update`], which reads the state, runs the rule, tells the worker which session is shown
//! (`set_shown`) and says whether anything visible changed and when a grace ends ([`Update::wake_in`]: one one-shot timer,
//! `TIMER_MEDIA_GRACE`). The bar item and an open popover then read [`view`], [`others`] and [`source_of`]. Nothing runs in
//! between: no timer, no polling.
//!
//! **For the bar item and the popover**: read with [`view`], [`others`] and [`source_of`]; act with [`command`],
//! [`command_for`] and [`pick`]; tell the worker what you need with [`set_bar_cover_px`] and [`set_big_cover_px`] (the bar's and the popover's cover boxes
//! in physical pixels; without it no cover is read) and [`set_timeline_wanted`] (while the popover is open and visible).
//! All of them return at once. UI thread only (the state is thread-local).

use std::cell::{Cell, RefCell};

use dbb_config::Settings;

pub mod select;
pub mod source;
pub mod timeline;
pub mod volume;

pub use dbb_win::media::{Command, Controls, Session, State, Status};
pub use select::View;
pub use source::{RunningApp, Source};

use crate::apps::{AppId, AppInfo};
use select::Chooser;
use source::Sources;

/// `top_bar.media` is on (docs/media-player.md 7): the worker runs and the item and the popover exist.
pub fn media_enabled(settings: &Settings) -> bool {
    settings.top_bar.media
}

/// What the UI thread keeps of the media state.
#[derive(Default)]
struct Media {
    chooser: Chooser,
    /// The state of the last [`update`] (what [`others`] ranks).
    state: State,
    sources: Sources,
    /// The last id given to the worker's `set_shown` (`None` before the first call).
    sent: Option<Option<u64>>,
    /// The running apps changed since the last [`Media::update`].
    apps_changed: bool,
}

thread_local! {
    static MEDIA: RefCell<Media> = RefCell::new(Media::default());
}

/// What [`update`] found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Update {
    /// Something the bar item or the popover shows changed.
    pub changed: bool,
    /// Milliseconds until a grace ends: arm the one-shot `TIMER_MEDIA_GRACE` and call [`update`] when it fires.
    pub wake_in: Option<u32>,
}

/// What [`Media::update`] decided, for the caller to carry out.
struct Outcome {
    update: Update,
    /// The id for the worker's `set_shown`, when it differs from the last one given.
    shown: Option<Option<u64>>,
}

impl Media {
    /// The window model's running apps (pushed by the app when they change); the next update reports it.
    fn set_apps(&mut self, apps: Vec<RunningApp>) {
        self.apps_changed |= self.sources.set_apps(apps);
    }

    /// Applies `state` (the worker's, or empty while it is unavailable) at time `now`.
    fn update(&mut self, state: State, now: u64) -> Outcome {
        let step = self.chooser.update(&state, now);
        self.state = state;
        let mut changed = step.changed | std::mem::take(&mut self.apps_changed);
        changed |= self.sources.take_ready();
        // Ask for every player's name now, so it is there when a row or the item first draws it.
        for s in &self.state.sessions {
            self.sources.source(&s.aumid);
        }
        let live = self.chooser.live_id();
        let shown = (self.sent != Some(live)).then_some(live);
        self.sent = Some(live);
        Outcome {
            update: Update {
                changed,
                wake_in: step.wake_in.map(|ms| ms.min(u64::from(u32::MAX)) as u32),
            },
            shown,
        }
    }
}

/// Starts the media service: its changes post `WM_APP_MEDIA`. Harmless when it runs already.
pub fn start() {
    if let Err(e) = dbb_win::media::start(crate::msgs::post_media) {
        log::warn!("media: {e}");
        return;
    }
    // A worker that was stopped forgot the boxes: it is told again.
    let ask = COVER_ASK.with(Cell::get);
    dbb_win::media::set_cover_px(ask.small(), ask.big);
}

/// Stops the media service and forgets what it published (the setting went off, or the UI leaves).
pub fn stop() {
    dbb_win::media::stop();
    MEDIA.with(|m| *m.borrow_mut() = Media::default());
}

/// The explorer restarted or the session was unlocked: the worker asks for the manager again when it has none.
pub fn refresh() {
    dbb_win::media::refresh();
}

/// Reads the worker's state and applies the rule.
pub fn update() -> Update {
    let state = dbb_win::media::state();
    let state = if state.available {
        state
    } else {
        State::default()
    };
    let out = MEDIA.with(|m| m.borrow_mut().update(state, dbb_win::media::now_ms()));
    if let Some(id) = out.shown {
        dbb_win::media::set_shown(id);
    }
    // The popover's volume row: the watcher's change is a change of what the popover shows.
    let mut update = out.update;
    update.changed |= volume::take_dirty();
    update
}

/// What is shown now; `None`: no item (nothing plays or was played, or the service is off or unavailable).
pub fn view() -> Option<View> {
    MEDIA.with(|m| m.borrow().chooser.view())
}

/// The other players for the popover's list, best first, at most four.
pub fn others() -> Vec<Session> {
    MEDIA.with(|m| {
        let m = m.borrow();
        m.chooser.others(&m.state)
    })
}

/// The name and icon of the app behind `aumid`.
pub fn source_of(aumid: &str) -> Source {
    MEDIA.with(|m| m.borrow_mut().sources.source(aumid))
}

thread_local! {
    /// The apps of the window model with their windows, for "Open <app>": it decides as a dock click does
    /// (`apps::click`). The model lives in the app (`apps::Tracker`), out of the popover's reach: the app copies it here
    /// whenever the model's dock view changes.
    static APPS: RefCell<Vec<AppInfo>> = const { RefCell::new(Vec::new()) };
}

/// The app's copy of the window model as far as media needs it (the model changed): the running apps, for matching a
/// session to its app (`source`), and every app with its windows, for "Open <app>". The next [`update`] reports a change
/// of the running apps.
pub fn set_apps(running: Vec<RunningApp>, apps: Vec<AppInfo>) {
    MEDIA.with(|m| m.borrow_mut().set_apps(running));
    APPS.with(|a| *a.borrow_mut() = apps);
}

/// The model's view of the source app `running` (`Source::running`), for "Open <app>"; `None` when it is not there.
pub fn app_of(running: Option<&AppId>) -> Option<AppInfo> {
    let id = running?;
    APPS.with(|a| a.borrow().iter().find(|app| &app.id == id).cloned())
}

/// The model's view of the app that one of `ids` names (the identities a launch shows up as), running or only starting
/// (`AppInfo::starting`: launched by us, no window yet): a second "Open <app>" finds the start under way and leaves it.
pub fn app_in(ids: &[AppId]) -> Option<AppInfo> {
    APPS.with(|a| a.borrow().iter().find(|app| ids.contains(&app.id)).cloned())
}

/// The user picked player `id` in the popover: it is shown while the pick holds (`docs/media-player.md` 3). Posts the
/// message that makes the app apply it.
pub fn pick(id: u64) {
    MEDIA.with(|m| m.borrow_mut().chooser.pick(id, dbb_win::media::now_ms()));
    crate::msgs::post_media();
}

/// `command` on the shown session; nothing while it has left (the grace) or nothing is shown.
pub fn command(command: Command) {
    if let Some(id) = MEDIA.with(|m| m.borrow().chooser.live_id()) {
        dbb_win::media::command(id, command);
    }
}

/// `command` on session `id` (a row of "Other players": its play/pause, without picking it).
pub fn command_for(id: u64, command: Command) {
    dbb_win::media::command(id, command);
}

/// `true` while the shown session's timeline is wanted: the popover is open, or pinned and visible.
pub fn set_timeline_wanted(wanted: bool) {
    dbb_win::media::set_timeline_wanted(wanted);
}

/// Who asked for which cover box, in physical pixels. The worker takes one `small` for every session, so it is the larger
/// of the bar's and the popover's; `big` is the popover's alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct CoverAsk {
    bar: Option<u32>,
    popover: Option<u32>,
    big: Option<u32>,
}

impl CoverAsk {
    /// What the worker is given as `small`: `None` (no box) is smaller than any size.
    fn small(self) -> Option<u32> {
        self.bar.max(self.popover)
    }
}

thread_local! {
    static COVER_ASK: Cell<CoverAsk> = const { Cell::new(CoverAsk { bar: None, popover: None, big: None }) };
}

/// Changes the ask and tells the worker.
fn ask_cover(change: impl FnOnce(&mut CoverAsk)) {
    let ask = COVER_ASK.with(|c| {
        let mut ask = c.get();
        change(&mut ask);
        c.set(ask);
        ask
    });
    dbb_win::media::set_cover_px(ask.small(), ask.big);
}

/// The popover's cover boxes in physical pixels: `small` for its rows, `big` for its large cover (`None` while it is
/// closed). The bar's own box ([`set_bar_cover_px`]) is kept: the worker reads the larger `small`. The popover asks for
/// its `big` alone ([`set_big_cover_px`]); this is what the tests use to ask for both.
#[cfg(test)]
pub fn set_cover_px(small: Option<u32>, big: Option<u32>) {
    ask_cover(|a| {
        a.popover = small;
        a.big = big;
    });
}

/// The top bar's cover box in physical pixels (`None`: the item shows no cover). The popover's `big` is kept.
pub fn set_bar_cover_px(px: Option<u32>) {
    ask_cover(|a| a.bar = px);
}

/// Only the popover's large cover box (`None` while it is closed): the bar's and the popover's `small` boxes stay.
pub fn set_big_cover_px(big: Option<u32>) {
    ask_cover(|a| a.big = big);
}

#[cfg(test)]
mod tests;
