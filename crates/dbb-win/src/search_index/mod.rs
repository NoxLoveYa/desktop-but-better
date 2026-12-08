//! The Windows Search index worker: file queries over OLE DB (start-launcher.md A4.2).
//!
//! One thread, `dbb-launcher-files` (MTA), started at the first [`Index::query`] and parked on a condvar. One query
//! runs at a time. A new request replaces any waiting one (latest wins); each carries a generation, and a finished
//! query whose answer a newer request already supersedes is not reported at all. The caller still checks the
//! generation of every answer it gets (the shell may have moved on while the answer was in flight).
//!
//! The OLE DB session (`ISearchManager` to the catalog's connection string, `IDataInitialize`, one session) opens at
//! the first query after [`Index::release`] and stays until the next release. A failed query (the `WSearch` service
//! stopped, the provider missing) drops the session and answers `Err`; the next query opens it again. One `info` line
//! per session says why. No cancel call and no command timeout is relied on: a running query is left to finish.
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
type Launch = Box<dyn FnOnce(Arc<Mailbox>) + Send>;

/// Handle on the files worker.
pub struct Index {
    mailbox: Arc<Mailbox>,
    /// The thread spawner, taken by the first query.
    launch: Mutex<Option<Launch>>,
}

impl Index {
    /// Makes the handle; no thread and no COM yet. `notify(generation, answer)` runs on the worker thread (the shell
    /// posts a message to its window there).
    pub fn start(notify: impl Fn(u64, Result<Vec<FileHit>, String>) + Send + 'static) -> Self {
        Self::with_backend(Box::new(notify), oledb::OleDb::new)
    }

    fn with_backend<B: Backend + 'static>(
        notify: Notify,
        make: impl FnOnce() -> B + Send + 'static,
    ) -> Self {
        let launch: Launch = Box::new(move |mailbox| {
            let spawned = std::thread::Builder::new()
                .name("dbb-launcher-files".into())
                .spawn(move || {
                    run(&mailbox, &notify, make());
                });
            if let Err(e) = spawned {
                log::warn!("launcher files worker did not start: {e}");
            }
        });
        Self {
            mailbox: Arc::new(Mailbox::default()),
            launch: Mutex::new(Some(launch)),
        }
    }

    /// Asks for the files matching `sql` (built by `dbb_launcher::index_sql::build`). Replaces a query that has not
    /// started yet; one that runs is left to finish. An older generation than one already sent is ignored.
    pub fn query(&self, generation: u64, sql: String) {
        self.mailbox.post_query(generation, sql);
        let launch = self.launch.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(launch) = launch {
            launch(Arc::clone(&self.mailbox));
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
