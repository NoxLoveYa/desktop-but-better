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

/// The state of one thread and the handlers waiting for it.
pub struct Serial<S> {
    state: RefCell<Option<S>>,
    queue: RefCell<VecDeque<(Tag, Job<S>)>>,
    /// The handler that holds the state now.
    running: Cell<Option<Tag>>,
    /// Queued while a handler held the state, since the last summary.
    held: Cell<Option<Held>>,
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
            log::warn!(
                "{} message(s) arrived inside the handler of {} and were queued behind it (first {}, last {})",
                h.count,
                h.by,
                h.first,
                h.last
            );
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
mod tests {
    use std::rc::Rc;

    use super::*;

    #[derive(Default)]
    struct Log(Vec<u32>);

    fn serial() -> Rc<Serial<Log>> {
        let s = Rc::new(Serial::new());
        s.set(Log::default());
        s
    }

    fn seen(s: &Serial<Log>) -> Vec<u32> {
        s.peek(|l| l.0.clone()).unwrap()
    }

    #[test]
    fn a_job_runs_at_once() {
        let s = serial();
        assert!(!s.run(Tag(1, 0), |l| l.0.push(1)));
        assert_eq!(seen(&s), [1]);
    }

    #[test]
    fn a_nested_dispatch_is_replayed_in_order_after_the_outer_handler() {
        let s = serial();
        let inner = s.clone();
        s.run(Tag(1, 0), move |l| {
            l.0.push(1);
            // A pumping call inside the handler dispatches two more messages.
            assert!(
                !inner.run(Tag(2, 0), |l| l.0.push(2)),
                "the handler that holds the state replays them"
            );
            inner.run(Tag(3, 0), |l| l.0.push(3));
            // Not run yet: the outer handler still holds the state.
            l.0.push(10);
        });
        assert_eq!(seen(&s), [1, 10, 2, 3]);
    }

    #[test]
    fn a_dispatch_inside_a_replayed_handler_goes_to_the_back_of_the_queue() {
        let s = serial();
        let (a, b) = (s.clone(), s.clone());
        s.run(Tag(1, 0), move |_| {
            a.run(Tag(2, 0), move |l| {
                l.0.push(2);
                b.run(Tag(4, 0), |l| l.0.push(4));
            });
            a.run(Tag(3, 0), |l| l.0.push(3));
        });
        assert_eq!(seen(&s), [2, 3, 4]);
    }

    #[test]
    fn the_state_is_not_borrowed_while_the_queue_drains() {
        // Every job sees the state free of other borrows: `peek` from outside works between runs.
        let s = serial();
        let inner = s.clone();
        s.run(Tag(1, 0), move |_| {
            inner.run(Tag(2, 0), |l| l.0.push(2));
        });
        assert_eq!(seen(&s), [2]);
        assert!(s.peek(|_| ()).is_some());
    }

    #[test]
    fn peek_and_take_wait_for_nobody() {
        let s = serial();
        let inner = s.clone();
        s.run(Tag(1, 0), move |_| {
            assert!(inner.peek(|_| ()).is_none(), "the handler holds the state");
            assert!(inner.take().is_none());
            assert!(
                !inner.drain(),
                "a wake while a handler runs does nothing: the handler replays"
            );
        });
        assert!(s.take().is_some());
    }

    #[test]
    fn without_state_a_job_is_dropped_and_the_queue_does_not_stick() {
        let s: Serial<Log> = Serial::new();
        s.run(Tag(1, 0), |l| l.0.push(1));
        s.set(Log::default());
        s.run(Tag(2, 0), |l| l.0.push(2));
        assert_eq!(seen(&s), [2]);
    }

    /// Replays until nothing is left, as the wake messages do; the number of replays.
    fn drain_all(s: &Serial<Log>) -> usize {
        let mut turns = 0;
        while s.drain() {
            turns += 1;
            assert!(turns < 1000, "the queue does not shrink");
        }
        turns
    }

    #[test]
    fn no_job_is_dropped_however_many_are_waiting() {
        // The old cap (1024) dropped the jobs past it, which could leave a one-in-flight flag set for good.
        const N: u32 = 1034;
        let s = serial();
        let inner = s.clone();
        let more = s.run(Tag(1, 0), move |_| {
            for i in 0..N {
                inner.run(Tag(i, 0), move |l| l.0.push(i));
            }
        });
        assert!(more, "the replay is bounded: the rest waits for a wake");
        drain_all(&s);
        assert_eq!(
            seen(&s),
            (0..N).collect::<Vec<_>>(),
            "every job ran, in order"
        );
    }

    #[test]
    fn a_replay_stops_after_its_job_budget_and_the_wake_runs_the_rest_in_order() {
        let s = Rc::new(Serial::<Log>::with_budget(3, Duration::from_secs(60)));
        s.set(Log::default());
        let inner = s.clone();
        let more = s.run(Tag(1, 0), move |l| {
            l.0.push(0);
            for i in 1..=10 {
                inner.run(Tag(i, 0), move |l| l.0.push(i));
            }
        });
        assert!(more);
        assert_eq!(
            seen(&s),
            [0, 1, 2],
            "the outer job and the next two, then the loop gets its turn"
        );
        assert!(s.drain());
        assert_eq!(seen(&s), [0, 1, 2, 3, 4, 5]);
        assert!(s.drain());
        assert!(!s.drain(), "the last jobs: nothing left");
        assert_eq!(seen(&s), (0..=10).collect::<Vec<_>>());
        assert!(!s.drain(), "an empty queue stays quiet");
    }

    #[test]
    fn a_replay_stops_after_its_time_budget() {
        let s = Rc::new(Serial::<Log>::with_budget(
            usize::MAX,
            Duration::from_millis(1),
        ));
        s.set(Log::default());
        let inner = s.clone();
        // The first job holds the state while three slow ones arrive; the first of those outlasts the budget.
        let more = s.run(Tag(0, 0), move |l| {
            l.0.push(0);
            for j in 1..4 {
                inner.run(Tag(j, 0), move |l| {
                    std::thread::sleep(Duration::from_millis(10));
                    l.0.push(j);
                });
            }
        });
        assert!(more);
        let after_first = seen(&s);
        assert!(
            after_first.len() < 4,
            "the replay returned before the queue was empty: {after_first:?}"
        );
        drain_all(&s);
        assert_eq!(seen(&s), [0, 1, 2, 3]);
    }

    #[test]
    fn messages_that_arrive_inside_a_handler_are_counted_for_one_summary() {
        let s = serial();
        let inner = s.clone();
        s.run(Tag(7, 0), move |_| {
            for i in 0..5 {
                inner.run(Tag(0x200 + i, 0), |_| {});
            }
            let h = inner.held.get().expect("counted, not logged one by one");
            assert_eq!(
                (h.count, h.first, h.last, h.by),
                (5, Tag(0x200, 0), Tag(0x204, 0), Tag(7, 0))
            );
        });
        assert!(
            s.held.get().is_none(),
            "the summary was logged when the handler returned"
        );
    }

    #[test]
    fn a_tag_prints_the_message_and_the_timer_id() {
        assert_eq!(Tag(0x113, 0).to_string(), "0x113");
        assert_eq!(Tag(0x113, 2).to_string(), "0x113/0x2");
    }
}
