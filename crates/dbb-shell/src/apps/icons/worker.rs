//! The icon worker: the jobs and results, the STA thread that renders them, and the retry of a first failure.

use std::{
    collections::VecDeque,
    panic::AssertUnwindSafe,
    sync::{
        mpsc::{self, RecvTimeoutError, Sender},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
    UI::WindowsAndMessaging::PostMessageW,
};

use super::{
    render::{render, render_resource, render_thumb},
    type_icon::{render_folder, render_type},
    IconImage, IconKey, Kind, Notify,
};

pub(super) struct Job {
    pub(super) key: IconKey,
    /// Parsing names to try in order.
    pub(super) names: Vec<String>,
    /// A thumbnail job of a cloud placeholder: never download the file for it (`SIIGBF_INCACHEONLY`).
    pub(super) placeholder: bool,
    /// A failed render was already put off once ([`RETRY_AFTER`]): a second failure is final.
    pub(super) retried: bool,
}

pub(super) struct Done {
    pub(super) key: IconKey,
    pub(super) image: Option<IconImage>,
}

/// Results the worker has produced and the UI thread has not taken yet.
pub(super) type Outbox = Arc<Mutex<Vec<Done>>>;

/// The worker thread, started with the first request.
pub(super) struct Worker {
    tx: Option<Sender<Job>>,
    pub(super) outbox: Outbox,
    notify: Notify,
}

impl Worker {
    pub(super) fn new(notify: Notify) -> Self {
        Self {
            tx: None,
            outbox: Outbox::default(),
            notify,
        }
    }

    pub(super) fn submit(&mut self, job: Job) {
        // A worker that died (a panic outside the guarded render) is started again once.
        for _ in 0..2 {
            if self.tx.is_none() {
                let (tx, rx) = mpsc::channel::<Job>();
                let outbox = self.outbox.clone();
                let notify = self.notify;
                if let Err(e) = std::thread::Builder::new()
                    .name("dbb-icons".into())
                    .spawn(move || run(rx, outbox, notify))
                {
                    log::error!("icon worker: {e}");
                    return;
                }
                self.tx = Some(tx);
            }
            match self.tx.as_ref().map(|tx| {
                tx.send(Job {
                    key: job.key.clone(),
                    names: job.names.clone(),
                    placeholder: job.placeholder,
                    retried: false,
                })
            }) {
                Some(Ok(())) => return,
                _ => self.tx = None,
            }
        }
        log::error!("icon worker: cannot start");
    }
}

fn run(rx: mpsc::Receiver<Job>, outbox: Outbox, notify: Notify) {
    // SAFETY: balanced with `CoUninitialize` at the end; the shell's image factory wants an STA.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    // The thread parks on the channel until a job arrives (or, with a retry waiting, until it is due); it ends when the
    // cache (the sender) is dropped.
    // The last post failed: the UI was not told that results wait, so the next job posts again whatever the outbox holds.
    let mut unposted = false;
    let mut deferred: Deferred<Job> = Deferred::default();
    loop {
        let now = Instant::now();
        let job = match deferred.pop_due(now) {
            Some(job) => job,
            None => {
                let got = match deferred.wait(now) {
                    Some(d) => rx.recv_timeout(d),
                    None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                };
                match got {
                    Ok(job) => job,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        };
        let image = std::panic::catch_unwind(AssertUnwindSafe(|| render_job(&job))).unwrap_or(None);
        let done = match settle(job, image) {
            Settled::Retry(job) => {
                // The other icons go on meanwhile; this one is asked again when its time is due.
                deferred.push(Instant::now() + RETRY_AFTER, job);
                continue;
            }
            Settled::Done(done) => done,
        };
        let first = {
            let mut o = outbox.lock().unwrap_or_else(|e| e.into_inner());
            let first = o.is_empty();
            o.push(done);
            first
        };
        crate::trace::count("icon-job", 0);
        if (first || unposted) && notify.hwnd != 0 {
            // SAFETY: a plain call; a window that is gone makes it fail, which is fine.
            unposted = unsafe {
                PostMessageW(
                    Some(HWND(notify.hwnd as *mut _)),
                    notify.msg,
                    WPARAM(0),
                    LPARAM(0),
                )
            }
            .is_err();
        }
    }
    if com {
        // SAFETY: pairs with the successful `CoInitializeEx` above.
        unsafe { CoUninitialize() };
    }
}

/// Renders what the job's key kind asks for.
fn render_job(job: &Job) -> Option<IconImage> {
    let px = job.key.px;
    let name = job.names.first().map(String::as_str).unwrap_or_default();
    match job.key.kind {
        Kind::Icon => render(&job.names, px),
        Kind::Type => render_type(job.key.type_ext()?, px),
        Kind::Folder => render_folder(px),
        Kind::Thumb { .. } => render_thumb(name, px, job.placeholder),
        Kind::Resource { index } => render_resource(name, index, px),
    }
}

/// How long the worker leaves a failed icon before it asks the shell for it once more.
const RETRY_AFTER: Duration = Duration::from_millis(500);

/// What a render's outcome means for its job.
pub(super) enum Settled {
    Done(Done),
    /// Failed for the first time: ask again after [`RETRY_AFTER`].
    Retry(Job),
}

/// A failure is kept for good ([`State::Failed`]), and the shell fails transiently while it is busy (start-up, a hung
/// app), which left a pin with an empty square for the whole run: a first failure is asked again once, later, without
/// holding up the icons behind it (a dead pin or a URL pin always fails).
pub(super) fn settle(mut job: Job, image: Option<IconImage>) -> Settled {
    if image.is_none() && !job.retried {
        job.retried = true;
        Settled::Retry(job)
    } else {
        Settled::Done(Done {
            key: job.key,
            image,
        })
    }
}

/// Items with a due time, earliest first among equal pushes in order.
pub(super) struct Deferred<T> {
    items: VecDeque<(Instant, T)>,
}

impl<T> Default for Deferred<T> {
    fn default() -> Self {
        Self {
            items: VecDeque::new(),
        }
    }
}

impl<T> Deferred<T> {
    pub(super) fn push(&mut self, due: Instant, item: T) {
        let at = self.items.partition_point(|(d, _)| *d <= due);
        self.items.insert(at, (due, item));
    }

    /// The earliest item whose time is up at `now`.
    pub(super) fn pop_due(&mut self, now: Instant) -> Option<T> {
        if self.items.front().is_some_and(|(d, _)| *d <= now) {
            self.items.pop_front().map(|(_, item)| item)
        } else {
            None
        }
    }

    /// How long until the earliest item is due; `None` when nothing waits.
    pub(super) fn wait(&self, now: Instant) -> Option<Duration> {
        self.items
            .front()
            .map(|(d, _)| d.saturating_duration_since(now))
    }
}
