//! What the launcher reads from the system, and how it gets to the UI thread (`docs/start-launcher.md` 3, 4.2, 4.3, 4.5,
//! 5, 7.1).
//!
//! Every worker (the apps folder, the Control Panel, the places, the files index, the Settings index reader, the recent list, the
//! Windows Update question, the account name, a power call) hands its result to one [`Mailbox`]. The first message of a
//! burst posts one `WM_APP_LAUNCHER_DATA` to the app window; the UI thread's turn drains the box
//! (`Launcher::on_data`). A worker's callback only pushes and posts: it never calls into the launcher, so a callback
//! that runs on the thread that stops its worker, or synchronously inside `Index::query` with locks held, cannot
//! deadlock. A post to a window that is gone is dropped.
//!
//! [`Os`] is the seam to the system: [`system::System`] starts the real workers, the tests of the launcher bring their
//! own fake.

mod cmd_reads;
mod recent;
mod settings;
mod settings_match;
mod system;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use dbb_launcher::catalog::{Doc, Folded};
use dbb_launcher::intent::{Power, ProcRef};
use dbb_launcher::run::RunWords;
use dbb_win::apps_folder::AppsEvent;
use dbb_win::control_panel::CplEvent;
use dbb_win::places::Place;
use dbb_win::process::ProcInfo;
use dbb_win::search_index::FileHit;
use dbb_win::session::PowerError;

use super::commands::run::RunError;
pub(super) use system::{post_to, System};

/// Extra search words of the built-in Settings pages as the Settings index gave them, by the page's `ms-settings:`
/// URI (`settings`).
pub(super) type RawWords = HashMap<&'static str, Vec<String>>;

/// The same words folded (`catalog::fold_text`) on the Settings worker, so a catalog rebuild on the UI thread does not
/// fold them again.
pub(super) type Words = HashMap<&'static str, Vec<Folded>>;

/// A running worker; dropping it ends the worker (it may wait for the thread, so [`retire`] it off the UI thread).
pub(super) type Guard = Box<dyn Send>;

/// One result of a worker.
#[derive(Debug)]
pub(super) enum Msg {
    /// The apps folder's list or failure; `epoch` names the worker that sent it.
    Apps { epoch: u64, event: AppsEvent },
    /// The Control Panel's list or failure.
    Cpl { epoch: u64, event: CplEvent },
    /// The answer to the file query of `generation`.
    Files {
        generation: u64,
        answer: Result<Vec<FileHit>, String>,
    },
    /// The extra words of the Settings pages, read from the Settings app's index files.
    Words { epoch: u64, words: Arc<Words> },
    /// The recent files read for the panel open numbered `token`.
    Recent { token: u64, docs: Vec<Doc> },
    /// The system places as the shell names them, read for the open numbered `epoch`.
    Places { epoch: u64, places: Arc<Vec<Place>> },
    /// The Windows Update question asked for the cache epoch `epoch`.
    Updates {
        epoch: u64,
        answer: Result<bool, String>,
    },
    /// The account name.
    User(String),
    /// What `session::perform` said about `action` (the plain action the user meant).
    Power {
        action: Power,
        result: Result<(), PowerError>,
    },
    /// The running programs read for the listing numbered `token`, or why they could not be.
    Procs {
        token: u64,
        answer: Result<Vec<ProcInfo>, String>,
    },
    /// An end of processes: the ones Windows refused to end (the new listing follows as [`Msg::Procs`]).
    Ended { refused: Vec<ProcRef> },
    /// The program names of the Run command's completions, read for `token`.
    RunWords { token: u64, words: Arc<RunWords> },
    /// What `ShellExecuteExW` said about `line`, run on the Enter at `tick` (`GetTickCount`).
    Ran {
        line: String,
        tick: u32,
        result: Result<(), RunError>,
    },
}

/// The workers' one mailbox.
pub(super) struct Mailbox {
    queue: Mutex<Vec<Msg>>,
    /// A post is on its way (or the box is not drained yet): no second post.
    posted: AtomicBool,
    /// Posts the wake-up message; false when the window is gone.
    post: Box<dyn Fn() -> bool + Send + Sync>,
}

impl Mailbox {
    pub(super) fn new(post: impl Fn() -> bool + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            queue: Mutex::new(Vec::new()),
            posted: AtomicBool::new(false),
            post: Box::new(post),
        })
    }

    /// Adds a message and posts the wake-up unless one is already on its way. Of two file answers only the newer
    /// generation stays; the rest keep their order. Never blocks on anything but the short queue lock.
    pub(super) fn push(&self, msg: Msg) {
        {
            let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            if let Msg::Files { generation, .. } = &msg {
                let newest =
                    |m: &Msg| matches!(m, Msg::Files { generation: g, .. } if g >= generation);
                if queue.iter().any(newest) {
                    return;
                }
                queue.retain(|m| !matches!(m, Msg::Files { .. }));
            }
            queue.push(msg);
        }
        if !self.posted.swap(true, Ordering::AcqRel) && !(self.post)() {
            // The window is gone: a later push tries again.
            self.posted.store(false, Ordering::Release);
        }
    }

    /// Takes every message, oldest first, and allows the next post.
    pub(super) fn drain(&self) -> Vec<Msg> {
        self.posted.store(false, Ordering::Release);
        std::mem::take(&mut *self.queue.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// The files worker as the launcher uses it.
pub(super) trait FileIndex {
    /// Asks for the files of `sql`; the answer comes through the mailbox with the same generation.
    fn query(&self, generation: u64, sql: String);
    /// The panel closed: drop a waiting query and the session.
    fn release(&self);
}

/// Everything the launcher asks of the system, to start a worker or read a fact.
pub(super) trait Os {
    /// Starts the apps folder worker (`dbb-launcher-apps`).
    fn start_apps(&self, mail: Arc<Mailbox>, epoch: u64) -> Guard;
    /// Starts the Control Panel worker (`dbb-launcher-cpl`).
    fn start_cpl(&self, mail: Arc<Mailbox>, epoch: u64) -> Guard;
    /// The files worker handle; no thread yet.
    fn start_index(&self, mail: Arc<Mailbox>) -> Box<dyn FileIndex>;
    /// Reads and resolves the Settings index files on a worker, then posts [`Msg::Words`].
    fn read_settings(&self, mail: Arc<Mailbox>, epoch: u64);
    /// Reads the Recent folder on a worker, then posts [`Msg::Recent`].
    fn read_recent(&self, mail: Arc<Mailbox>, token: u64);
    /// Reads the system places on a worker (`dbb-launcher-places`), then posts [`Msg::Places`].
    fn read_places(&self, mail: Arc<Mailbox>, epoch: u64);
    /// Asks Windows Update on a worker (`dbb-launcher-wu`), then posts [`Msg::Updates`] (also when the worker fails).
    /// Whether the worker started; when it did not, no answer will come.
    fn ask_updates(&self, mail: Arc<Mailbox>, epoch: u64) -> bool;
    /// Reads the account name on a worker, then posts [`Msg::User`].
    fn read_user(&self, mail: Arc<Mailbox>);
    /// Lists the running programs on a worker (`dbb-launcher-procs`), then posts [`Msg::Procs`] (also when it fails).
    fn read_procs(&self, mail: Arc<Mailbox>, token: u64);
    /// Reads the program names on a worker (`dbb-launcher-path`), then posts [`Msg::RunWords`]. Whether the worker
    /// started; when it did not, no answer will come.
    fn read_run_words(&self, mail: Arc<Mailbox>, token: u64) -> bool;
    /// `GetTickCount`: the clock the user's last input is measured on.
    fn tick(&self) -> u32;
    /// Whether Windows keeps recent items (`recent::tracking_on`).
    fn recent_tracking(&self) -> bool;
    /// The user's decimal separator.
    fn decimal(&self) -> char;
    /// Today as a day number (days since a fixed origin, the unit of the usage file).
    fn today(&self) -> u32;
    /// The account name before the worker has read the real one.
    fn user_fallback(&self) -> String;
}

/// Drops `guard` on a thread of its own: stopping a worker may wait for it (a read in progress finishes first, the
/// Control Panel's drop waits up to two seconds), and the UI thread must not. When no thread can start, the closure
/// (and with it the guard) is dropped right here.
pub(super) fn retire(guard: Guard) {
    let _ = std::thread::Builder::new()
        .name("dbb-launcher-stop".into())
        .spawn(move || drop(guard));
}

#[cfg(test)]
mod tests;
