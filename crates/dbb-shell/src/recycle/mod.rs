//! The Recycle Bin on the dock (`docs/dock-extras.md` 5): its state, kept current without polling.
//!
//! ```text
//! machine.rs   Machine   when to ask for a query, what the settle timer does (pure)
//! worker.rs    Worker    the `dbb-recycle` STA thread: query, delete to the bin, empty
//! mod.rs       State     the UI-thread holder: the shell's change registration, the timer, the worker, the two icons
//! ```
//!
//! # Flow
//!
//! The shell posts `WM_APP_BIN_NOTIFY` when something in the bin changes ([`State::on_notify`] only arms
//! `TIMER_BIN_SETTLE`, 300 ms); the timer asks the worker for one query ([`State::on_timer`]); the worker answers with
//! `WM_APP_BIN` ([`State::on_events`]). Our own delete and empty end with a query of their own. No timer runs at rest.
//!
//! # The icon
//!
//! The two states are two resource keys (`IconKey::resource`) read once each from where Windows keeps them
//! ([`location`]); the dock draws the one the state names, so a change of state is a redraw of that slot and the shared
//! cache's freeze (one key by identity, the first state kept) cannot happen.

mod machine;
mod worker;

use std::path::PathBuf;

use dbb_win::recycle_bin::{self, BinIcons, IconLocation, Registration};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};

use crate::msgs::dock_extras::{TIMER_BIN_SETTLE, WM_APP_BIN, WM_APP_BIN_NOTIFY};
use machine::{Machine, Out, Timer, SETTLE_MS};
use worker::{Event, Job, Worker};

/// The icon location of the bin in one state.
pub fn location(icons: &BinIcons, full: bool) -> &IconLocation {
    if full {
        &icons.full
    } else {
        &icons.empty
    }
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
        let mut state = Self {
            app,
            machine: Machine::default(),
            worker,
            icons: None,
            _registration: registration,
        };
        state.ask();
        state
    }

    /// A query out of turn: the bin's menu needs a current count, the session was unlocked.
    pub fn ask(&mut self) {
        let out = self.machine.ask();
        self.apply(out);
    }

    /// `WM_APP_BIN_NOTIFY` (`wParam`, `lParam` as the shell posted them): whatever the event, the query is the truth, so
    /// this only (re)starts the settle timer. The notification handle is taken and released.
    pub fn on_notify(&mut self, wparam: usize, lparam: isize) {
        let event = recycle_bin::notification_event(WPARAM(wparam), LPARAM(lparam));
        log::trace!("recycle bin: shell event {event:?}");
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

    /// The bin is drawn full.
    pub fn is_full(&self) -> bool {
        self.machine.is_full()
    }

    /// Items in the bins as last read.
    pub fn items(&self) -> i64 {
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
