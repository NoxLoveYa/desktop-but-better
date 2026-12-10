//! The Start launcher's core (`docs/start-launcher.md` 3 to 7, 10, 11.4 L11): the shell-side owner of the launcher's
//! data. It holds the sources (apps folder, Control Panel items, Settings pages, files, recent files), the search
//! catalog, the pins, the usage history, the pending-updates cache and the user's name, and it runs every intent the
//! panel hands over. No window and no painting: the panel (`panel/`, L15) and the app wiring (L12) call the
//! [`Launcher`] API below.
//!
//! Threads and messages: every worker posts into one mailbox and one `WM_APP_LAUNCHER_DATA`; the app calls
//! [`Launcher::on_data`] and then [`Launcher::take_requests`] on its turn. Nothing polls and nothing runs on a timer
//! of its own: the one deadline ([`Launcher::deadline`]) belongs to the app's timer.

mod act;
mod catalog;
pub(crate) mod commands;
mod history;
mod panel;
mod path;
mod pins;
pub(crate) mod power;
mod receive;
mod sources;
pub(crate) mod summon;
mod sync;
mod updates;
pub(crate) mod windows;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod testutil;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use ::windows::Win32::UI::WindowsAndMessaging::WM_APP;
use dbb_config::Settings;
use dbb_launcher::catalog::{Catalog, Doc, Engine, Facts, Tile};
use dbb_launcher::intent::{Intent, Need, Power};
use dbb_launcher::usage::Usage;
use dbb_win::apps_folder::AppEntry;
use dbb_win::control_panel::CplItem;
use dbb_win::places::Place;

use act::{Ctx, RealRunner, Runner};
use history::History;
use pins::Pins;
use power::{PowerState, Refusal};
use sources::{retire, FileIndex, Guard, Mailbox, Os, System, Words};

/// New data from a launcher worker is in the mailbox (any thread posts it; one message per burst): the app calls
/// [`Launcher::on_data`] and then [`Launcher::take_requests`] on its turn of the message loop. Listed in `msgs::APP_MESSAGES` by L12.
pub(crate) const WM_APP_LAUNCHER_DATA: u32 = WM_APP + 0x83;

/// What the app must do after an intent or a worker's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AppRequest {
    /// Open Windows' own Start (the panel's footer item).
    WindowsStart,
    /// A restart or shutdown was refused: open the launcher on the cursor's monitor; its panel reads
    /// [`Launcher::refusal`] and shows the text (and, for other users, the armed "... anyway" row).
    PowerRefused(Refusal),
    /// A run (`>`) failed: open the launcher on the cursor's monitor with `>line` in the field and `note` under it, but
    /// only when the user gave no input since `tick` (the Enter, `GetTickCount`); otherwise the app logs it.
    RunFailed {
        line: String,
        note: String,
        tick: u32,
    },
}

/// The `launcher.*` settings the core acts on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Cfg {
    enabled: bool,
    file_search: bool,
    recent_files: bool,
    history: bool,
    windows: bool,
    engine: Engine,
}

/// Whether the Settings index words have been asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WordsState {
    Idle,
    Reading,
}

/// Everything outside the process the launcher touches; the real one is [`Parts::system`].
struct Parts {
    os: Box<dyn Os>,
    runner: Box<dyn Runner>,
    /// Posts `WM_APP_LAUNCHER_DATA` (false when the window is gone).
    post: Box<dyn Fn() -> bool + Send + Sync>,
    clock: Box<dyn Fn() -> Instant>,
    settings_file: Option<PathBuf>,
    history_file: Option<PathBuf>,
}

impl Parts {
    fn system(notify_hwnd: isize) -> Self {
        Self {
            os: Box::new(System),
            runner: Box::new(RealRunner),
            post: Box::new(sources::post_to(notify_hwnd)),
            clock: Box::new(Instant::now),
            settings_file: dbb_config::settings_path(),
            history_file: dbb_config::settings_dir().map(|d| d.join(history::FILE_NAME)),
        }
    }
}

/// What the app holds for the launcher.
pub(crate) struct Launcher {
    cfg: Cfg,
    os: Box<dyn Os>,
    runner: Box<dyn Runner>,
    clock: Box<dyn Fn() -> Instant>,
    mail: Arc<Mailbox>,
    /// The first layout reported `DBB_UI_READY`: the apps thread may start.
    ui_ready: bool,
    /// A panel has opened since the launcher was turned on: the Control Panel thread may start.
    panel_seen: bool,
    /// The panel is open (between `panel_opened` and `panel_closed`).
    open: bool,
    /// The last built catalog is for a launcher that is on.
    catalog_on: bool,
    /// Worker epochs: a message of another epoch comes from a worker that was stopped.
    epoch: u64,
    apps: Option<Guard>,
    apps_epoch: u64,
    apps_list: Option<Arc<Vec<AppEntry>>>,
    cpl: Option<Guard>,
    cpl_epoch: u64,
    cpl_list: Option<Arc<Vec<CplItem>>>,
    /// The system places as the shell named them at the last open; only the newest read (`places_epoch`) is taken.
    places_list: Option<Arc<Vec<Place>>>,
    places_epoch: u64,
    /// A places read is on its way: an open does not start a second one (the answer is for `places_epoch`).
    places_reading: bool,
    words: Arc<Words>,
    words_state: WordsState,
    words_epoch: u64,
    catalog: Arc<Catalog>,
    /// Which catalog app a window belongs to (§2.1.2), rebuilt with the catalog.
    links: windows::Links,
    /// The windows and programs the app took from the window model for the open panel.
    fed: windows::Fed,
    /// The commands' state: run words, the kill mode's listing and windows.
    cmd: commands::State,
    index: Option<Box<dyn FileIndex>>,
    files: Option<(u64, Vec<Doc>)>,
    /// The newest file generation asked for; an older answer is dropped. Never reset.
    query_generation: u64,
    files_error_logged: bool,
    recent: Vec<Doc>,
    recent_token: u64,
    /// Windows keeps recent items (read at each open).
    tracking: bool,
    pins: Pins,
    history: History,
    updates: updates::Cache,
    power: PowerState,
    user: String,
    user_asked: bool,
    decimal: char,
    requests: Vec<AppRequest>,
}

impl Launcher {
    /// Makes the core for the app window `notify_hwnd` (it receives `WM_APP_LAUNCHER_DATA`). With
    /// `launcher.enabled` off nothing starts and nothing is read.
    pub(crate) fn new(settings: &Settings, notify_hwnd: isize) -> Self {
        Self::with_parts(settings, Parts::system(notify_hwnd))
    }

    fn with_parts(settings: &Settings, parts: Parts) -> Self {
        let user = parts.os.user_fallback();
        let decimal = parts.os.decimal();
        let mut launcher = Self {
            cfg: Cfg::default(),
            mail: Mailbox::new(parts.post),
            os: parts.os,
            runner: parts.runner,
            clock: parts.clock,
            ui_ready: false,
            panel_seen: false,
            open: false,
            catalog_on: false,
            epoch: 0,
            apps: None,
            apps_epoch: 0,
            apps_list: None,
            cpl: None,
            cpl_epoch: 0,
            cpl_list: None,
            places_list: None,
            places_epoch: 0,
            places_reading: false,
            words: Arc::default(),
            words_state: WordsState::Idle,
            words_epoch: 0,
            catalog: Arc::default(),
            links: windows::Links::default(),
            fed: windows::Fed::default(),
            cmd: commands::State::default(),
            index: None,
            files: None,
            query_generation: 0,
            files_error_logged: false,
            recent: Vec::new(),
            recent_token: 0,
            tracking: true,
            pins: Pins::new(parts.settings_file),
            history: History::new(parts.history_file),
            updates: updates::Cache::default(),
            power: PowerState::default(),
            user,
            user_asked: false,
            decimal,
            requests: Vec::new(),
        };
        launcher.apply_settings(settings);
        launcher
    }

    /// The settings changed (or were reloaded): starts and stops the workers, applies the history setting (off deletes
    /// the file) and takes the pin lists. Call [`Launcher::deadline`] again afterwards.
    pub(crate) fn apply_settings(&mut self, settings: &Settings) {
        let l = &settings.launcher;
        self.cfg = Cfg {
            enabled: l.enabled,
            file_search: l.file_search,
            recent_files: l.recent_files,
            history: l.history,
            windows: l.windows,
            engine: commands::engine_of(l.web_engine),
        };
        self.cmd.on = l.enabled && l.commands;
        if !self.cmd.on {
            self.cmd = commands::State::default();
        }
        self.pins.apply(settings);
        self.history.apply(self.cfg.enabled, self.cfg.history);
        if !self.cfg.recent_files {
            self.recent.clear();
            self.recent_token += 1;
        }
        self.reconcile();
    }

    /// The first layout reported `DBB_UI_READY`: starts the apps thread (when the launcher is on).
    pub(crate) fn ui_ready(&mut self) {
        self.ui_ready = true;
        self.reconcile();
    }

    fn next_epoch(&mut self) -> u64 {
        self.epoch += 1;
        self.epoch
    }

    /// Makes the workers, the catalog and the lists match the settings and the state of the app.
    fn reconcile(&mut self) {
        let on = self.cfg.enabled;
        let mut dirty = on != self.catalog_on;
        self.catalog_on = on;
        dirty |= self.sync_apps(on && self.ui_ready);
        dirty |= self.sync_cpl(on && self.panel_seen);
        self.sync_index(on && self.cfg.file_search);
        if !on {
            // A places read still on its way is of the old epoch and is dropped.
            self.places_epoch = 0;
            self.places_reading = false;
            dirty |= self.places_list.take().is_some();
            self.words = Arc::default();
            self.words_state = WordsState::Idle;
            self.panel_seen = false;
            self.files = None;
            self.recent.clear();
        } else if !self.user_asked {
            self.user_asked = true;
            self.os.read_user(Arc::clone(&self.mail));
        }
        if dirty {
            self.rebuild();
        }
    }

    fn rebuild(&mut self) {
        self.catalog = if self.catalog_on {
            let lists = catalog::Lists {
                apps: self.apps_list.as_deref().map_or(&[][..], Vec::as_slice),
                cpl: self.cpl_list.as_deref().map_or(&[][..], Vec::as_slice),
                places: self.places_list.as_deref().map_or(&[][..], Vec::as_slice),
                words: &self.words,
            };
            Arc::new(catalog::build(&lists, &catalog::fold_text))
        } else {
            Arc::default()
        };
        self.links = windows::Links::new(&self.catalog);
    }

    fn recent_on(&self) -> bool {
        self.cfg.enabled && self.cfg.recent_files && self.tracking
    }

    /// The search catalog (an `Arc`: an open panel keeps the one it was built with).
    pub(crate) fn catalog(&self) -> Arc<Catalog> {
        Arc::clone(&self.catalog)
    }

    /// The launcher's pin tiles, in order. Right after `execute` of a pin intent they are the file as written. While
    /// `launcher.pinned` is absent they are the copy of the dock's pins the first open writes.
    pub(crate) fn pins(&self) -> Vec<Tile> {
        self.pins.tiles()
    }

    /// The recent files (at most five) as of the last read; empty while the section is off.
    pub(crate) fn recent(&self) -> Vec<Doc> {
        if self.recent_on() {
            self.recent.clone()
        } else {
            Vec::new()
        }
    }

    /// The newest file answer of the open panel and its generation; `None` before one came.
    pub(crate) fn files(&self) -> Option<(u64, Vec<Doc>)> {
        self.files.clone()
    }

    pub(crate) fn usage(&self) -> &Usage {
        self.history.usage()
    }

    pub(crate) fn facts(&self) -> Facts {
        Facts {
            updates_pending: self.updates.pending(),
            file_search: self.cfg.enabled && self.cfg.file_search && self.index.is_some(),
            recent: self.recent_on(),
            history: self.cfg.enabled && self.cfg.history,
            decimal: self.decimal,
            now_day: self.os.today(),
            apps_loaded: self.apps_list.is_some(),
            windows: self.cfg.enabled && self.cfg.windows,
            commands: self.cmd.on,
            engine: self.cfg.engine,
        }
    }

    /// The account name for the footer (the login name until the display name is read).
    pub(crate) fn user(&self) -> String {
        self.user.clone()
    }

    /// The panel opened: reads the recent files on a worker, asks Windows Update when the answer is missing or older
    /// than ten minutes, starts the Control Panel thread (the first time), reads the places on a worker, writes the pin copy when `launcher.pinned`
    /// is absent, and lets a held power refusal be shown at this open. Call it after reading the lists for the panel's
    /// session (they are right before it too: `pins()` already holds the copy).
    pub(crate) fn panel_opened(&mut self) {
        let now = (self.clock)();
        self.open = true;
        self.power.opened(now);
        if !self.cfg.enabled {
            return;
        }
        self.panel_seen = true;
        self.decimal = self.os.decimal();
        self.tracking = self.os.recent_tracking();
        self.files_error_logged = false;
        self.reconcile();
        self.pins.seed();
        // The places' names and folders are read again at each open, on a worker, one read at a time (a read still on
        // its way keeps its epoch, so its answer is taken); a change rebuilds the catalog.
        if !self.places_reading {
            self.places_reading = true;
            self.places_epoch = self.next_epoch();
            self.os
                .read_places(Arc::clone(&self.mail), self.places_epoch);
        }
        if self.recent_on() {
            self.recent_token += 1;
            self.os
                .read_recent(Arc::clone(&self.mail), self.recent_token);
        }
        if let Some(epoch) = self.updates.ask(now) {
            if !self.os.ask_updates(Arc::clone(&self.mail), epoch) {
                self.updates.not_started();
            }
        }
    }

    /// The panel closed: releases the files session, drops the file answer, schedules the history write and starts the
    /// power action that waited for the close. Call [`Launcher::deadline`] again afterwards.
    pub(crate) fn panel_closed(&mut self) {
        let now = (self.clock)();
        self.open = false;
        if let Some(index) = &self.index {
            index.release();
        }
        self.files = None;
        self.cmd.procs.clear();
        self.cmd.words.panel_closed(now);
        self.fed = windows::Fed::default();
        self.ask_deferred_run();
        self.history.close(now);
        if let Some((power, action)) = self.power.closed() {
            act::run_power(&*self.runner, &self.mail, power, action);
        }
    }

    /// Runs one intent. `WindowsStart` comes back as a request; so does nothing else directly (a refused power action
    /// arrives later through [`Launcher::take_requests`]). Call [`Launcher::deadline`] again afterwards.
    pub(crate) fn execute(&mut self, intent: Intent) -> Option<AppRequest> {
        if let Intent::Need(need) = intent {
            if need == Need::Processes {
                // The session entered the kill mode and dropped its list: the old listing goes too.
                self.cmd.procs.forget_list();
                self.fed.procs = None;
            }
            self.need(need);
            return None;
        }
        // A close asked of a program's windows may end it: the listing is read again (a forced end does it itself).
        let relist = matches!(intent, Intent::EndProcesses { force: false, .. });
        let mut cx = Ctx {
            runner: &*self.runner,
            mail: &self.mail,
            history: &mut self.history,
            pins: &mut self.pins,
            power: &mut self.power,
            index: self.index.as_deref(),
            query_generation: &mut self.query_generation,
            cmd: &mut self.cmd,
            day: self.os.today(),
            now: (self.clock)(),
            tick: self.os.tick(),
        };
        let request = act::run(&mut cx, intent);
        if relist {
            self.need(Need::Processes);
        }
        request
    }

    /// The held refusal of a power action, for the panel to show at this open; `None` when there is none.
    pub(crate) fn refusal(&self) -> Option<Refusal> {
        self.power.refusal((self.clock)()).cloned()
    }

    /// The second Enter on the armed "... anyway" row: runs the forced twin of `action`, which must be the action of
    /// the held refusal (other users signed in); once. Anything else does nothing and returns `false`: a plain action
    /// never forces, and the "anyway" actions exist only after the plain one was refused.
    pub(crate) fn execute_anyway(&mut self, action: Power) -> bool {
        let Some(twin) = self.power.take_anyway(action, (self.clock)()) else {
            log::warn!("launcher: {action:?} anyway refused: nothing was refused before");
            return false;
        };
        if self.power.may_start(action, twin) {
            act::run_power(&*self.runner, &self.mail, action, twin);
        }
        true
    }

    /// The PC resumed from sleep: the pending-updates cache is dropped.
    pub(crate) fn on_resume(&mut self) {
        self.updates.resume();
    }

    /// When the app's deadline timer must call [`Launcher::on_deadline`] (the history write); `None` when nothing waits.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.history.deadline()
    }

    pub(crate) fn on_deadline(&mut self, now: Instant) {
        self.history.write_if_due(now);
    }

    /// Writes the history pick that still waits for its deadline (the session ends: one atomic file write).
    pub(crate) fn flush_history(&mut self) {
        self.history.flush();
    }

    /// Opens the panel on the monitor `at` (the cursor's when `None`; nothing happens when it is open). `seq`: the open
    /// number [`crate::switcher::hook::decode_launcher`] gave, for the type-ahead (`None`: an open the keyboard did not
    /// make). `settings` gives the dock's pins and `motion.animations`. See `panel` for how the app drives an open panel.
    pub(crate) fn open(
        &mut self,
        ctx: &crate::popup::Context<'_>,
        settings: &Settings,
        at: Option<dbb_win::backdrop::Rect>,
        seq: Option<u32>,
    ) -> Result<(), String> {
        panel::open(self, ctx, settings, at, seq)
    }

    /// Closes the panel if it is open and runs what it left for the launcher.
    pub(crate) fn close(&mut self) {
        panel::close(self);
    }

    /// Closes an open panel, else opens it (a Win tap, the logo, the dock's Start item).
    pub(crate) fn toggle(
        &mut self,
        ctx: &crate::popup::Context<'_>,
        settings: &Settings,
        at: Option<dbb_win::backdrop::Rect>,
        seq: Option<u32>,
    ) -> Result<(), String> {
        if panel::is_open() {
            panel::close(self);
            return Ok(());
        }
        panel::open(self, ctx, settings, at, seq)
    }

    pub(crate) fn is_open(&self) -> bool {
        panel::is_open()
    }

    /// The cursor is at `at` (screen pixels): an open panel that is on another monitor follows it, with its close and
    /// open motions, keeping its session. Cheap when the cursor is on the panel's monitor.
    pub(crate) fn follow_cursor(&self, at: (i32, i32)) {
        panel::follow_cursor(at);
    }

    /// The app's turn after `WM_APP_LAUNCHER_DATA`, once [`Launcher::on_data`] ran: runs what the panel left for the
    /// launcher (a pick's intents, a forced power action, "closed") and hands an open panel the newest data. The requests
    /// that gave back wait in [`Launcher::take_requests`].
    pub(crate) fn sync_panel(&mut self) {
        panel::sync(self);
    }
}

impl Drop for Launcher {
    fn drop(&mut self) {
        self.history.flush();
        for guard in [self.apps.take(), self.cpl.take()].into_iter().flatten() {
            retire(guard);
        }
    }
}
