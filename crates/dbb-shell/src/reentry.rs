//! Handlers that run one at a time, in arrival order, even when a call inside one of them pumps messages.
//!
//! The UI state sits in a [`Serial`]. A message handler is a job: [`Serial::run`] runs it at once, or, when another
//! handler holds the state (a blocking COM call, a modal loop or a sent message dispatched our window procedure inside
//! it), queues it. The handler that holds the state replays the queue, in order, when it returns. A message is
//! therefore never dropped: the frame clock, the tracker's "something to do" notification and the one-in-flight
//! flags of `msgs` all rely on every posted message being handled once.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fmt;
use std::time::{Duration, Instant};

/// A handler that takes longer than this is logged: while it runs nothing else of the UI does.
const SLOW_HANDLER: Duration = Duration::from_millis(100);
/// Most jobs kept while a handler is busy. A real burst is a handful; more means a loop.
const MAX_QUEUED: usize = 1024;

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

/// The state of one thread and the handlers waiting for it.
pub struct Serial<S> {
    state: RefCell<Option<S>>,
    queue: RefCell<VecDeque<(Tag, Job<S>)>>,
    /// The handler that holds the state now.
    running: Cell<Option<Tag>>,
}

impl<S> Serial<S> {
    pub const fn new() -> Self {
        Self { state: RefCell::new(None), queue: RefCell::new(VecDeque::new()), running: Cell::new(None) }
    }

    /// Installs the state. Jobs that came earlier were dropped (there was nothing to run them on).
    pub fn set(&self, state: S) {
        self.queue.borrow_mut().clear();
        *self.state.borrow_mut() = Some(state);
    }

    /// Takes the state away (the end of the run); waiting jobs are dropped with it. `None` while a handler holds it.
    pub fn take(&self) -> Option<S> {
        let state = self.state.try_borrow_mut().ok()?.take();
        self.queue.borrow_mut().clear();
        state
    }

    /// Reads the state without waiting: `None` while a handler holds it or when there is none.
    pub fn peek<R>(&self, f: impl FnOnce(&S) -> R) -> Option<R> {
        let slot = self.state.try_borrow().ok()?;
        slot.as_ref().map(f)
    }

    /// Runs `job` on the state: now when no handler holds it, else after the handler that does (and after the jobs
    /// queued before this one). With no state the job is dropped.
    pub fn run(&self, tag: Tag, job: impl FnOnce(&mut S) + 'static) {
        {
            let mut queue = self.queue.borrow_mut();
            if queue.len() >= MAX_QUEUED {
                log::error!("message {tag}: {MAX_QUEUED} handlers are waiting; dropped");
                return;
            }
            queue.push_back((tag, Box::new(job)));
        }
        let Ok(mut slot) = self.state.try_borrow_mut() else {
            log::warn!(
                "message {tag} arrived inside the handler of {}; it runs when that handler returns ({} waiting)",
                self.running.get().map_or_else(|| "?".to_string(), |t| t.to_string()),
                self.queue.borrow().len()
            );
            return;
        };
        loop {
            // The queue is not borrowed while a job runs: a job may reach `run` again through a pumping call.
            let next = self.queue.borrow_mut().pop_front();
            let Some((tag, job)) = next else { break };
            let Some(state) = slot.as_mut() else { continue };
            self.running.set(Some(tag));
            let started = Instant::now();
            job(state);
            let took = started.elapsed();
            if took >= SLOW_HANDLER {
                log::warn!("handler of message {tag} took {} ms; the UI thread was blocked meanwhile", took.as_millis());
            }
        }
        self.running.set(None);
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
        s.run(Tag(1, 0), |l| l.0.push(1));
        assert_eq!(seen(&s), [1]);
    }

    #[test]
    fn a_nested_dispatch_is_replayed_in_order_after_the_outer_handler() {
        let s = serial();
        let inner = s.clone();
        s.run(Tag(1, 0), move |l| {
            l.0.push(1);
            // A pumping call inside the handler dispatches two more messages.
            inner.run(Tag(2, 0), |l| l.0.push(2));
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
        s.run(Tag(1, 0), move |_| inner.run(Tag(2, 0), |l| l.0.push(2)));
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

    #[test]
    fn a_runaway_queue_is_capped() {
        let s = serial();
        let inner = s.clone();
        s.run(Tag(1, 0), move |_| {
            for i in 0..MAX_QUEUED as u32 + 10 {
                inner.run(Tag(i, 0), move |l| l.0.push(i));
            }
        });
        assert_eq!(seen(&s).len(), MAX_QUEUED);
    }

    #[test]
    fn a_tag_prints_the_message_and_the_timer_id() {
        assert_eq!(Tag(0x113, 0).to_string(), "0x113");
        assert_eq!(Tag(0x113, 2).to_string(), "0x113/0x2");
    }
}
