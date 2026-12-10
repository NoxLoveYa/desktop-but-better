//! The restart of `dbb-jump` after its idle exit: the next request starts a thread on the same memory.

use std::{
    cell::Cell,
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc,
    },
    time::Duration,
};

use dbb_win::jumplist::{appid::Stamp, read::CustomList, Destination, Error};

use super::*;
use crate::dock::jump::{worker::JumpRequest, worker::Source, Known};

/// A jump list source on paper: one AppID with an automatic file; every read is counted.
struct Counting(Arc<AtomicU32>);

impl Source for Counting {
    fn stamp(&self, _: &str) -> Stamp {
        Stamp {
            automatic: Some(1),
            custom: None,
        }
    }

    fn pinned(&self, _: &str) -> Result<Vec<Destination>, Error> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Ok(Vec::new())
    }

    fn custom(&self, _: &str) -> Result<CustomList, Error> {
        unreachable!("the stamp has no custom file")
    }

    fn documents(&self, _: &str, _: Known, _: u32) -> Result<Vec<Destination>, Error> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Ok(Vec::new())
    }

    fn remove(&self, _: &str, _: &str) -> Result<bool, Error> {
        Ok(false)
    }
}

fn request(ticket: u64) -> JumpRequest {
    JumpRequest {
        ticket,
        ids: vec!["app".into()],
        per_section: 8,
        tracking: true,
        aumid: None,
        image: None,
    }
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("{what}");
}

#[test]
fn a_request_after_the_idle_exit_starts_a_thread_that_hits_the_cache() {
    let reads = Arc::new(AtomicU32::new(0));
    let starts = Cell::new(0);
    let mut start = |memory: &SharedMemory| {
        starts.set(starts.get() + 1);
        Worker::spawn(
            Counting(reads.clone()),
            |_| {},
            Box::new(|_, _, _| None),
            Duration::from_millis(30),
            memory.clone(),
        )
    };
    let mut state = State::default();
    assert!(state.send_with(&mut start, |w| w.request(request(1))));
    assert_eq!(starts.get(), 1);
    wait_until("the first answer", || {
        state.worker.as_ref().is_some_and(|w| w.take(1).is_some())
    });
    let after_first = reads.load(Ordering::Relaxed);
    assert!(after_first > 0, "the first request reads");
    wait_until("the idle exit", || {
        state.worker.as_ref().is_some_and(|w| !w.is_running())
    });

    assert!(state.send_with(&mut start, |w| w.request(request(2))));
    assert_eq!(starts.get(), 2, "the next request starts a thread");
    wait_until("the second answer", || {
        state.worker.as_ref().is_some_and(|w| w.take(2).is_some())
    });
    assert_eq!(
        reads.load(Ordering::Relaxed),
        after_first,
        "the restarted thread answered from the cache"
    );
}

#[test]
fn a_worker_that_cannot_start_is_not_tried_again() {
    let starts = Cell::new(0);
    let mut start = |_: &SharedMemory| {
        starts.set(starts.get() + 1);
        None
    };
    let mut state = State::default();
    assert!(!state.send_with(&mut start, |w| w.request(request(1))));
    assert!(!state.send_with(&mut start, |w| w.request(request(2))));
    assert_eq!(starts.get(), 1);
}
