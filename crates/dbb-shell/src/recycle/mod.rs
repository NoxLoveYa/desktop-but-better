//! The Recycle Bin on the dock (`docs/dock-extras.md` 5): its state, kept current without polling.
//!
//! ```text
//! machine.rs   Machine   when to ask for a query, what the settle timer does (pure)
//! worker.rs    Worker    the `dbb-recycle` STA thread: query, delete to the bin, empty
//! recycler.rs  Recycler  the `dbb-recycle-ops` STA thread: delete to the bin only, started on demand (bin icon off)
//! mod.rs       State     the UI-thread holder: the shell's change registration, the timer, the worker, the two icons
//! ```
//!
//! # Flow
//!
//! The shell posts `WM_APP_BIN_NOTIFY` when something in the bin changes ([`State::on_notify`] only arms
//! `TIMER_BIN_SETTLE`, 300 ms); the timer asks the worker for one query ([`State::on_timer`]); the worker answers with
//! `WM_APP_BIN` ([`State::on_events`]). Our own delete and empty end with a query of their own. No timer runs at rest.
//! Only these start a query: the start, a bin event (`SHCNE_UPDATEIMAGE`, which the shell sends for any icon anywhere,
//! is not registered), a change of the bin's icon key in the registry (`WM_APP_BIN_KEY`, the safety net for a full/empty
//! change that arrives as no bin event), our own delete or empty, and two user-driven moments: opening the bin's menu
//! ([`State::menu_opened`]) and unlocking the session ([`State::on_unlock`]). Each of those asks the worker, so nothing
//! waits on the UI thread, and none runs at rest. Every shell event and key change leaves one trace line.
//!
//! # The icon
//!
//! The two states are two resource keys (`IconKey::resource`) read once each from where Windows keeps them
//! ([`location`]); the dock draws the one the state names, so a change of state is a redraw of that slot and the shared
//! cache's freeze (one key by identity, the first state kept) cannot happen.

mod machine;
mod recycler;
mod worker;

use std::path::PathBuf;

use dbb_win::recycle_bin::{self, BinIcons, IconKeyWatch, IconLocation, Registration};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};

use crate::msgs::dock_extras::{TIMER_BIN_SETTLE, WM_APP_BIN, WM_APP_BIN_KEY, WM_APP_BIN_NOTIFY};
use machine::{Machine, Out, Timer, SETTLE_MS};
pub use recycler::Recycler;
use worker::{Event, Job, Worker};

/// The icon location of the bin in one state.
pub fn location(icons: &BinIcons, full: bool) -> &IconLocation {
    if full {
        &icons.full
    } else {
        &icons.empty
    }
}

/// Whether a shell event starts the settle timer: one of the registered ids, or one that could not be read (then the
/// state is unknown, and a query is the safe answer).
fn worth_a_query(event: Option<u32>) -> bool {
    event.is_none_or(recycle_bin::is_bin_event)
}

/// What a batch of the worker's events changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Update {
    /// The icon to draw is another one (the bin turned full or empty, or its locations arrived): redraw the bin's slot.
    pub icon: bool,
    /// The item count differs from the last answer.
    pub count: bool,
}

/// The bin's state on the UI thread. Made when the dock has the bin on, dropped when it goes off: the registration,
/// the timer and the worker all end with it.
pub struct State {
    app: isize,
    machine: Machine,
    worker: Option<Worker>,
    icons: Option<BinIcons>,
    /// `SHChangeNotifyRegister`; without it the state refreshes on the extra triggers only.
    _registration: Option<Registration>,
    /// The watch on the bin's icon key (a pool wait, nothing runs at rest).
    _icon_key: Option<IconKeyWatch>,
}

impl State {
    /// Registers for the shell's notifications on the app window, starts the worker and asks for the first query.
    pub fn start(app: isize) -> Self {
        let worker = Worker::start(|| {
            crate::msgs::post(WM_APP_BIN, 0, 0);
        });
        let registration = match recycle_bin::register(HWND(app as *mut _), WM_APP_BIN_NOTIFY) {
            Ok(r) => Some(r),
            Err(e) => {
                log::warn!("recycle bin: {e}; the icon refreshes on its other triggers only");
                None
            }
        };
        let icon_key = IconKeyWatch::start(move || {
            crate::msgs::post(WM_APP_BIN_KEY, 0, 0);
        });
        if icon_key.is_none() {
            log::debug!("recycle bin: the icon key is not watched");
        }
        let mut state = Self {
            app,
            machine: Machine::default(),
            worker,
            icons: None,
            _registration: registration,
            _icon_key: icon_key,
        };
        state.ask();
        state
    }

    /// A query out of turn, answered through the worker: the bin's menu opened, the session was unlocked.
    fn ask(&mut self) {
        let out = self.machine.ask();
        self.apply(out);
    }

    /// The session was unlocked (`WM_WTSSESSION_CHANGE`): the bin may have changed while it was locked.
    pub fn on_unlock(&mut self) {
        self.ask();
    }

    /// `WM_APP_BIN_NOTIFY` (`wParam`, `lParam` as the shell posted them): whatever the bin event, the query is the truth,
    /// so this only (re)starts the settle timer. The notification handle is taken and released. An event outside the
    /// registered set starts nothing.
    pub fn on_notify(&mut self, wparam: usize, lparam: isize) {
        let event = recycle_bin::notification_event(WPARAM(wparam), LPARAM(lparam));
        match event {
            Some(id) => log::trace!("recycle bin: shell event {id:#x}"),
            None => log::trace!("recycle bin: shell event unreadable"),
        }
        if !worth_a_query(event) {
            return;
        }
        let out = self.machine.notified();
        self.apply(out);
    }

    /// `WM_APP_BIN_KEY`: Explorer rewrote the bin's icon key, so the bin changed state: the settle timer starts.
    pub fn on_icon_key(&mut self) {
        log::trace!("recycle bin: icon key changed");
        let out = self.machine.notified();
        self.apply(out);
    }

    /// `TIMER_BIN_SETTLE`: 300 ms of quiet after the last notification: one query.
    pub fn on_timer(&mut self) {
        let out = self.machine.settled();
        self.apply(out);
    }

    /// `WM_APP_BIN`: takes what the worker queued.
    pub fn on_events(&mut self) -> Update {
        let mut update = Update::default();
        let events = self.worker.as_ref().map(Worker::take).unwrap_or_default();
        for event in events {
            match event {
                Event::Icons(icons) => {
                    update.icon |= self.icons.as_ref() != Some(&icons);
                    self.icons = Some(icons);
                }
                Event::State(result) => {
                    let answered = self.machine.answered(result);
                    update.icon |= answered.icon_changed;
                    update.count |= answered.state_changed;
                    self.apply(answered.out);
                }
            }
        }
        update
    }

    /// Moves `paths` to the bin (a drop on the bin, a stack's delete): Windows' own dialogs, then one query.
    pub fn recycle(&self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        log::debug!("recycle bin: {} item(s) to the bin", paths.len());
        self.send(Job::Recycle {
            owner: self.app,
            paths,
        });
    }

    /// Empties the bin with Windows' own confirmation, progress and sound, then one query.
    pub fn empty(&self) {
        self.send(Job::Empty { owner: self.app });
    }

    /// The bin's menu is opening: the last known item count for it ("Empty Recycle Bin" is off at 0). It never queries on
    /// this thread (the walk of every bin can take long); the worker's query, asked here, brings the count and the icon
    /// up to date, and the next menu shows it. A user-driven moment, so it costs nothing at rest. "Empty" ends with a
    /// query of its own ([`State::empty`]).
    pub fn menu_opened(&mut self) -> i64 {
        self.ask();
        self.machine.items()
    }

    /// The icon the dock draws now: `None` until the worker has read the locations.
    pub fn icon(&self) -> Option<&IconLocation> {
        self.icons
            .as_ref()
            .map(|i| location(i, self.machine.is_full()))
    }

    fn send(&self, job: Job) {
        if let Some(w) = &self.worker {
            w.send(job);
        }
    }

    fn apply(&mut self, out: Out) {
        match out.timer {
            Timer::Keep => {}
            Timer::Arm => crate::msgs::set_timer(TIMER_BIN_SETTLE, SETTLE_MS),
            Timer::Cancel => crate::msgs::kill_timer(TIMER_BIN_SETTLE),
        }
        if out.query {
            self.send(Job::Query);
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        crate::msgs::kill_timer(TIMER_BIN_SETTLE);
    }
}

#[cfg(test)]
mod tests;
