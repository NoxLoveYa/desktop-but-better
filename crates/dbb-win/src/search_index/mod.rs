//! The Windows Search index worker: file queries over OLE DB (start-launcher.md §4.2).
//!
//! One thread, `dbb-launcher-files` (MTA), started at the first [`Index::query`] and parked on a condvar. One query
//! runs at a time. A new request replaces any waiting one (latest wins); each carries a generation, and a finished
//! query whose answer a newer request already supersedes is not reported at all. The caller still checks the
//! generation of every answer it gets (the shell may have moved on while the answer was in flight).
//!
//! The OLE DB session (`ISearchManager` to the catalog's connection string, `IDataInitialize`, one session) opens at
//! the first query after [`Index::release`] and stays until the next release. A failed query (the `WSearch` service
//! stopped, the provider missing) drops the session and answers `Err`; the next query opens it again. One `info` line
//! per session says why. No cancel call is relied on: a running query is left to finish. Each command asks the provider
//! for a 2 s `DBPROP_COMMANDTIMEOUT` (optional: a provider that refuses it keeps working), and a query that takes
//! longer than that is logged at `debug`.
//!
//! [`Index`] never blocks its owner: dropping it tells the thread to end, which it does after the query in flight.

mod mailbox;
mod oledb;
mod rows;
#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex};

use mailbox::{Mailbox, Work};

/// One file or folder hit from the index.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileHit {
    /// `System.ItemPathDisplay`: the full path as the user sees it.
    pub path: String,
    /// `System.ItemNameDisplay`.
    pub name: String,
    /// `System.ItemTypeText` ("PDF File", "File folder").
    pub type_text: String,
    /// `System.DateModified` as a FILETIME (0 when the index has none).
    pub modified: i64,
    /// `System.Kind` holds "folder".
    pub folder: bool,
}

/// What the worker runs a query against; the real one is the OLE DB session, tests use a fake.
trait Backend {
    fn query(&mut self, sql: &str) -> Result<Vec<FileHit>, String>;
    fn release(&mut self);
}

type Notify = Box<dyn Fn(u64, Result<Vec<FileHit>, String>) + Send>;
/// The worker's body, handed to a [`Spawn`].
type Body = Box<dyn FnOnce() + Send>;
/// Runs a body on a new thread; the real one is `spawn_thread`, tests may refuse.
type Spawn = Box<dyn FnMut(Body) -> std::io::Result<()> + Send>;
/// Starts the worker for the query of the given generation; false when no thread could be made.
type Launch = Box<dyn FnMut(Arc<Mailbox>, u64) -> bool + Send>;
/// What the worker thread takes when it starts: the callback and the backend maker. It stays in its slot until a
/// thread has really started, so a refused spawn can be tried again.
type Parts<B> = Arc<Mutex<Option<(Notify, Box<dyn FnOnce() -> B + Send>)>>>;

fn spawn_thread(body: Body) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("dbb-launcher-files".into())
        .spawn(body)
        .map(drop)
}

/// Handle on the files worker.
pub struct Index {
    mailbox: Arc<Mailbox>,
    /// The thread starter; dropped once a thread runs, kept while spawning fails so the next query tries again.
    launch: Mutex<Option<Launch>>,
}

impl Index {
    /// Makes the handle; no thread and no COM yet. `notify(generation, answer)` runs on the worker thread (the shell
    /// posts a message to its window there); when the worker thread cannot be made it runs on the caller's thread
    /// inside [`Index::query`] with an `Err`, so it must not call `query`.
    pub fn start(notify: impl Fn(u64, Result<Vec<FileHit>, String>) + Send + 'static) -> Self {
        Self::with_backend(Box::new(notify), oledb::OleDb::new, Box::new(spawn_thread))
    }

    fn with_backend<B: Backend + 'static>(
        notify: Notify,
        make: impl FnOnce() -> B + Send + 'static,
        mut spawn: Spawn,
    ) -> Self {
        let parts: Parts<B> = Arc::new(Mutex::new(Some((notify, Box::new(make)))));
        let launch: Launch = Box::new(move |mailbox, generation| {
            let slot = Arc::clone(&parts);
            let body: Body = Box::new(move || {
                let taken = slot.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some((notify, make)) = taken {
                    run(&mailbox, &notify, make());
                }
            });
            let Err(e) = spawn(body) else {
                return true;
            };
            log::warn!("launcher files worker did not start: {e}");
            if let Some((notify, _)) = parts.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                notify(generation, Err(format!("file search did not start ({e})")));
            }
            false
        });
        Self {
            mailbox: Arc::new(Mailbox::default()),
            launch: Mutex::new(Some(launch)),
        }
    }

    /// Asks for the files matching `sql` (built by `dbb_launcher::index_sql::build`). Replaces a query that has not
    /// started yet; one that runs is left to finish.
    ///
    /// Generations increase for the life of the process and never restart, not even per panel session (the caller
    /// keeps one counter): a request older than one already sent is ignored, also after [`Index::release`], and the
    /// caller drops an answer whose generation is not its latest. If the worker thread cannot be made, `notify` gets
    /// `Err` for this generation and the next query tries again.
    pub fn query(&self, generation: u64, sql: String) {
        self.mailbox.post_query(generation, sql);
        let mut launch = self.launch.lock().unwrap_or_else(|e| e.into_inner());
        if launch
            .as_mut()
            .is_some_and(|start| start(Arc::clone(&self.mailbox), generation))
        {
            *launch = None;
        }
    }

    /// The panel closed: drop a waiting query and close the OLE DB session once the query in flight is done.
    pub fn release(&self) {
        self.mailbox.post_release();
    }
}

impl Drop for Index {
    fn drop(&mut self) {
        self.mailbox.post_stop();
    }
}

fn run(mailbox: &Mailbox, notify: &Notify, mut backend: impl Backend) {
    loop {
        match mailbox.wait() {
            Work::Stop => break,
            Work::Release => backend.release(),
            Work::Query { generation, sql } => {
                let answer = backend.query(&sql);
                if !mailbox.superseded() {
                    notify(generation, answer);
                }
            }
        }
    }
}
