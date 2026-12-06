//! Handlers that run one at a time, in arrival order, even when a call inside one of them pumps messages.
//!
//! The UI state sits in a [`Serial`]. A message handler is a job: [`Serial::run`] runs it at once, or, when another
//! handler holds the state (a blocking COM call, a modal loop or a sent message dispatched our window procedure inside
//! it), queues it. The handler that holds the state replays the queue, in order, when it returns. A message is
//! therefore never dropped: the frame clock, the tracker's "something to do" notification and the one-in-flight
//! flags of `msgs` all rely on every posted message being handled once.
//!
//! A replay is bounded ([`DRAIN_JOBS`] jobs, [`DRAIN_TIME`]): a job that pumps while messages keep arriving would
//! otherwise keep the replay from ever returning to the message loop (which waits on the settings folder and the guard
//! process too). What is left stays queued, in order; `run` and [`Serial::drain`] report it and the caller posts a wake
//! message whose handler calls [`Serial::drain`] on the next turn of the loop.

use std::cell::{Cell, RefCell, RefMut};
use std::collections::VecDeque;
use std::fmt;
use std::time::{Duration, Instant};

/// A handler that takes longer than this is logged: while it runs nothing else of the UI does.
const SLOW_HANDLER: Duration = Duration::from_millis(100);
/// Jobs one replay runs before it gives the message loop a turn.
const DRAIN_JOBS: usize = 64;
/// Time one replay runs before it gives the message loop a turn (checked between jobs).
const DRAIN_TIME: Duration = Duration::from_millis(50);
/// A queue this long is logged once: a real burst is a handful, more means a loop. Nothing is dropped for it.
const WARN_QUEUED: usize = 1024;

/// What a job answers to, for the log: the message and its `wParam` (the timer id of a `WM_TIMER`). 0 is the message
/// loop's own wake-up (settings file, guard process).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tag(pub u32, pub usize);

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.1 == 0 {
            write!(f, "{:#x}", self.0)
        } else {
            write!(f, "{:#x}/{:#x}", self.0, self.1)
        }
    }
}

type Job<S> = Box<dyn FnOnce(&mut S)>;

/// Messages that arrived inside a handler and were queued, for one summary line when the replay ends.
#[derive(Clone, Copy, Debug)]
struct Held {
    count: usize,
    first: Tag,
    last: Tag,
    /// The handler that held the state when the first one arrived.
    by: Tag,
}

/// The replay summary is logged at most this often; what it did not say is counted into the next line.
const WARN_EVERY: Duration = Duration::from_secs(60);

/// Rate limit of the "arrived inside a handler" warning: a handler that pumps messages in a loop would log a line per
/// replay.
#[derive(Clone, Copy, Debug, Default)]
struct Throttle {
    last: Option<Instant>,
    /// Messages of the summaries that were not logged since `last`.
    skipped: usize,
}

impl Throttle {
    /// A summary of `count` messages at `now`: `Some(total)` when it is logged (`total` counts the messages of the
    /// summaries held back before it too), `None` when it is held back (a line was logged less than [`WARN_EVERY`] ago).
    fn admit(&mut self, now: Instant, count: usize) -> Option<usize> {
        if self
            .last
            .is_some_and(|t| now.saturating_duration_since(t) < WARN_EVERY)
        {
            self.skipped += count;
            return None;
        }
        self.last = Some(now);
        Some(count + std::mem::take(&mut self.skipped))
    }
}

/// The state of one thread and the handlers waiting for it.
pub struct Serial<S> {
    state: RefCell<Option<S>>,
    queue: RefCell<VecDeque<(Tag, Job<S>)>>,
    /// The handler that holds the state now.
    running: Cell<Option<Tag>>,
    /// Queued while a handler held the state, since the last summary.
    held: Cell<Option<Held>>,
    /// When the summary of `held` was last logged.
    warn: Cell<Throttle>,
    /// Jobs and time of one replay.
    max_jobs: usize,
    max_time: Duration,
}

impl<S> Serial<S> {
    pub const fn new() -> Self {
        Self::with_budget(DRAIN_JOBS, DRAIN_TIME)
    }

    /// A replay stops after `max_jobs` jobs or `max_time` (whichever comes first); at least one job always runs.
    pub const fn with_budget(max_jobs: usize, max_time: Duration) -> Self {
        Self {
            state: RefCell::new(None),
            queue: RefCell::new(VecDeque::new()),
            running: Cell::new(None),
            held: Cell::new(None),
            warn: Cell::new(Throttle {
                last: None,
                skipped: 0,
            }),
            max_jobs,
            max_time,
        }
    }

    /// Installs the state. Jobs that came earlier were dropped (there was nothing to run them on).
    pub fn set(&self, state: S) {
        self.queue.borrow_mut().clear();
        self.held.set(None);
        *self.state.borrow_mut() = Some(state);
    }

    /// Takes the state away (the end of the run); waiting jobs are dropped with it. `None` while a handler holds it.
    pub fn take(&self) -> Option<S> {
        let state = self.state.try_borrow_mut().ok()?.take();
        self.queue.borrow_mut().clear();
        self.held.set(None);
        state
    }

    /// Reads the state without waiting: `None` while a handler holds it or when there is none.
    pub fn peek<R>(&self, f: impl FnOnce(&S) -> R) -> Option<R> {
        let slot = self.state.try_borrow().ok()?;
        slot.as_ref().map(f)
    }

    /// Runs `job` on the state: now when no handler holds it, else after the handler that does (and after the jobs
    /// queued before this one). With no state the job is dropped. `true` when jobs are still waiting after a bounded
    /// replay: the caller posts a wake message that calls [`Serial::drain`].
    pub fn run(&self, tag: Tag, job: impl FnOnce(&mut S) + 'static) -> bool {
        {
            let mut queue = self.queue.borrow_mut();
            queue.push_back((tag, Box::new(job)));
            if queue.len() == WARN_QUEUED {
                log::error!(
                    "message {tag}: {WARN_QUEUED} handlers are waiting; a loop? none is dropped"
                );
            }
        }
        let Ok(slot) = self.state.try_borrow_mut() else {
            // The summary is logged when the handler that holds the state is done (a burst of mouse moves would flood
            // the log with one line each).
            let by = self.running.get().unwrap_or_default();
            let held = match self.held.get() {
                Some(h) => Held {
                    count: h.count + 1,
                    last: tag,
                    ..h
                },
                None => Held {
                    count: 1,
                    first: tag,
                    last: tag,
                    by,
                },
            };
            self.held.set(Some(held));
            return false;
        };
        self.replay(slot)
    }

    /// Runs the jobs that wait, within the budget of one replay (the wake message's handler). `false` when nothing is
    /// left, or when a handler holds the state (it replays them when it returns). `true`: more is waiting.
    pub fn drain(&self) -> bool {
        match self.state.try_borrow_mut() {
            Ok(slot) => self.replay(slot),
            Err(_) => false,
        }
    }

    fn replay(&self, mut slot: RefMut<'_, Option<S>>) -> bool {
        let started = Instant::now();
        let mut ran = 0usize;
        let more = loop {
            // The queue is not borrowed while a job runs: a job may reach `run` again through a pumping call.
            let next = self.queue.borrow_mut().pop_front();
            let Some((tag, job)) = next else { break false };
            let Some(state) = slot.as_mut() else { continue };
            self.running.set(Some(tag));
            let job_started = Instant::now();
            job(state);
            let took = job_started.elapsed();
            if took >= SLOW_HANDLER {
                log::warn!(
                    "handler of message {tag} took {} ms; the UI thread was blocked meanwhile",
                    took.as_millis()
                );
            }
            ran += 1;
            if ran >= self.max_jobs || started.elapsed() >= self.max_time {
                break !self.queue.borrow().is_empty();
            }
        };
        self.running.set(None);
        drop(slot);
        if let Some(h) = self.held.take() {
            let mut warn = self.warn.get();
            let total = warn.admit(Instant::now(), h.count);
            self.warn.set(warn);
            if let Some(total) = total {
                log::warn!(
                    "{} message(s) arrived inside the handler of {} and were queued behind it (first {}, last {}){}",
                    h.count,
                    h.by,
                    h.first,
                    h.last,
                    if total > h.count {
                        format!("; {} more since the last warning", total - h.count)
                    } else {
                        String::new()
                    }
                );
            }
        }
        if more {
            log::debug!(
                "replay stopped after {ran} job(s) in {} ms; the rest runs on the next turn",
                started.elapsed().as_millis()
            );
        }
        more
    }
}

impl<S> Default for Serial<S> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
