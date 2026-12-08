//! The apps folder (`shell:AppsFolder`): enumerate, watch and debounce changes (start-launcher.md §3).
//!
//! [`start`] spawns the `dbb-launcher-apps` thread: a single-threaded COM apartment that reads the folder once (at
//! background priority), then sleeps in `MsgWaitForMultipleObjectsEx` on four kinds of wake source: a recursive change
//! notification on each of the two Start Menu program folders, an event set by the package catalog's install, update,
//! uninstall and status handlers, and the quit event. A change only marks the list dirty; the folder is read again 2 s
//! after the **last** change (the wait's timeout exists only while dirty). Nothing polls; idle is one parked thread.
//!
//! Each new list is handed to `notify` as one [`AppsEvent::List`], and only when it differs from the previous one.

mod enumerate;
mod plan;
mod watch;
mod worker;

use std::sync::Arc;
use std::thread::JoinHandle;

/// One entry of Windows' "All apps".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppEntry {
    /// The item's parsing name: an AUMID for a packaged app, a known-folder-relative id (`{GUID}\path\app.exe`) or an
    /// explicit AUMID for a shortcut. `shell:AppsFolder\<id>` starts it.
    pub id: String,
    /// The display name.
    pub name: String,
    /// The file the item points at (`System.Link.TargetParsingPath`), when it has one.
    pub target: Option<String>,
}

/// What the worker tells its owner. `notify` runs on the worker thread: post, do not work.
#[derive(Clone, Debug)]
pub enum AppsEvent {
    /// The whole list, deduplicated by id; replaces the previous one.
    List(Arc<Vec<AppEntry>>),
    /// A read failed (the call and its message). The worker keeps watching and reads again at the next change.
    Failed(String),
}

/// The running worker. Dropping it ends the thread and joins it (a read in progress finishes first).
pub struct Watcher {
    quit: Option<Arc<watch::Event>>,
    thread: Option<JoinHandle<()>>,
}

/// Starts the worker (COM STA, one thread named `dbb-launcher-apps`). It reads the folder at once and calls `notify`
/// with the first list; then it watches. A thread that cannot start is logged and reported as `Failed`.
pub fn start(notify: impl Fn(AppsEvent) + Send + 'static) -> Watcher {
    let quit = match watch::Event::new(true) {
        Ok(e) => Arc::new(e),
        Err(e) => {
            notify(AppsEvent::Failed(format!("CreateEventW: {e}")));
            return Watcher {
                quit: None,
                thread: None,
            };
        }
    };
    let worker_quit = quit.clone();
    let spawned = std::thread::Builder::new()
        .name("dbb-launcher-apps".into())
        .spawn(move || worker::run(&notify, &worker_quit));
    match spawned {
        Ok(thread) => Watcher {
            quit: Some(quit),
            thread: Some(thread),
        },
        Err(e) => {
            log::warn!("apps folder thread: {e}");
            Watcher {
                quit: None,
                thread: None,
            }
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        if let Some(quit) = &self.quit {
            quit.set();
        }
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                log::warn!("apps folder thread panicked");
            }
        }
    }
}

#[cfg(test)]
mod tests;
