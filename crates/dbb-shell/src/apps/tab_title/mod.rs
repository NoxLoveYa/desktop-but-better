//! The active tab's title for browsers whose window title lacks it (Arc and Dia: "Arc", "Dia"), for the top bar's title
//! after the app name (docs/shell-design.md 6.4). Chrome, Edge and Firefox put the tab in the window title and are not
//! touched. Event driven, through UI Automation, never on the UI thread:
//!
//! - [`TabTitles`] lives on the UI thread (in the top bars). [`TabTitles::sync`] runs on every change of the front
//!   windows: while a front window of such a browser is there (and `top_bar.window_title` is on) the worker watches it;
//!   when that ends the worker stops and the window's own title path takes over again.
//! - [`worker`] is one thread that starts on the first need and parks on a channel afterwards. It subscribes to the UIA
//!   events a tab switch raises, waits a short window after the first signal, reads the shown `Document`'s `Name` and
//!   queues a changed title for the UI thread, which gets [`WM_APP_TAB_TITLE`] ([`TabTitles::take_ready`]).
//! - [`plan`] holds the pure rules, [`browsers`] the table of browsers, [`uia`] the UIA calls.

mod browsers;
mod plan;
mod uia;
mod worker;

use std::collections::HashMap;

use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::WM_APP};

use super::{identity, AppId, Front, Hwnd};
pub use plan::title_for_bar;
use plan::{plan, Step};
use worker::{Msg, Worker};

/// The worker read a title: the top bars take it ([`TabTitles::take_ready`]) and draw. Next to the names worker's
/// `WM_APP + 0x62`; all ids are in `msgs::APP_MESSAGES`.
pub const WM_APP_TAB_TITLE: u32 = WM_APP + 0x63;

/// The watcher runs only in tests until it reads Arc safely (see `is_browser`).
const WATCH_ENABLED: bool = cfg!(test);

/// The tab titles of the front browser windows. Create it on the UI thread.
#[derive(Default)]
pub struct TabTitles {
    worker: Option<Worker>,
    /// The window the worker was told to watch.
    watching: Option<Hwnd>,
    /// The last title of `watching` the worker read (empty: it found none); `None` before the first read.
    title: Option<String>,
    /// Whether an app is a browser of the table, by app id (an image is read once per app; a process id is not kept: it is
    /// reused by other processes).
    kinds: HashMap<AppId, bool>,
}

impl TabTitles {
    /// The front windows changed (or the setting): start, keep or stop the watch. `fronts` are the front windows of the
    /// monitors, `foreground` the system's foreground window.
    pub fn sync(&mut self, enabled: bool, fronts: &[Front], foreground: Hwnd) {
        self.sync_with(enabled, fronts, foreground, &mut Worker::start);
    }

    /// [`TabTitles::sync`] with the worker's start injected.
    fn sync_with(
        &mut self,
        enabled: bool,
        fronts: &[Front],
        foreground: Hwnd,
        start: &mut dyn FnMut() -> Option<Worker>,
    ) {
        let browsers: Vec<Hwnd> = if enabled {
            fronts
                .iter()
                .filter(|f| self.is_browser(&f.app, f.hwnd))
                .map(|f| f.hwnd)
                .collect()
        } else {
            Vec::new()
        };
        match plan(enabled, &browsers, foreground, self.watching) {
            Step::Keep => {}
            Step::Stop => {
                self.watching = None;
                self.title = None;
                self.send(Msg::Stop, start);
            }
            Step::Start(h) => {
                self.watching = Some(h);
                self.title = None;
                self.send(Msg::Watch(h), start);
            }
        }
    }

    /// Takes the titles the worker read; `true` when the one of the watched window changed (the bars draw again).
    pub fn take_ready(&mut self) -> bool {
        self.accept(worker::take_ready())
    }

    fn accept(&mut self, ready: Vec<(Hwnd, String)>) -> bool {
        let mut changed = false;
        for (hwnd, title) in ready {
            // A result of a window that is not watched any more (the watch ended while it was read) is dropped.
            if self.watching == Some(hwnd) && self.title.as_deref() != Some(title.as_str()) {
                self.title = Some(title);
                changed = true;
            }
        }
        changed
    }

    /// The tab title of `hwnd` when it is the watched window and the worker read one (possibly empty); `None` otherwise:
    /// the window's own title is shown then.
    pub fn title_of(&self, hwnd: Hwnd) -> Option<&str> {
        if self.watching == Some(hwnd) {
            self.title.as_deref()
        } else {
            None
        }
    }

    fn is_browser(&mut self, id: &AppId, hwnd: Hwnd) -> bool {
        // Off (owner, 2026-12-07): reading Arc through UI Automation crashed Arc (selecting a YouTube tab while another
        // video played). The watcher stays off until it reads Arc without waking the web content's accessibility.
        if !WATCH_ENABLED {
            return false;
        }
        if let Some(known) = self.kinds.get(id) {
            return *known;
        }
        let image = || identity::image_path(identity::process_id(HWND(hwnd as *mut _)));
        let known = browsers::is_tab_browser(id, image);
        // A process id is reused by another process: only an app identity says the same thing next time.
        if !matches!(id, AppId::Process(_)) {
            self.kinds.insert(id.clone(), known);
        }
        known
    }

    /// Sends to the worker, starting it (`start`) on the first need. A worker that is gone is made again at the next need.
    fn send(&mut self, msg: Msg, start: &mut dyn FnMut() -> Option<Worker>) {
        if self.worker.is_none() {
            // Nothing to stop when no worker ever ran.
            if matches!(msg, Msg::Stop) {
                return;
            }
            self.worker = start();
        }
        if !self.worker.as_ref().is_some_and(|w| w.send(msg)) {
            self.worker = None;
            // The watch did not start: the window's own title shows, and the next front change tries again.
            self.watching = None;
        }
    }
}

#[cfg(test)]
mod tests;
