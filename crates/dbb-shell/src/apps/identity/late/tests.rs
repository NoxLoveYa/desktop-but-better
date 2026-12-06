use super::*;

#[test]
fn an_answer_in_time_is_taken() {
    let m = Arc::new(Meeting::new());
    let worker = m.clone();
    let t = std::thread::spawn(move || assert!(worker.deliver(Some("A!B".into())).is_ok()));
    assert_eq!(
        m.wait(Duration::from_secs(5)),
        Some(Some("A!B".to_string()))
    );
    t.join().unwrap();
}

fn at(ms: u64) -> Instant {
    // A fixed origin far enough from the clock's start that `ms` can be subtracted from it as well.
    static ORIGIN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    *ORIGIN.get_or_init(Instant::now) + Duration::from_millis(ms)
}

/// A window `n` of process `pid`.
fn k(n: isize, pid: u32) -> Key {
    (n, pid)
}

#[test]
fn an_answer_that_comes_after_the_asker_gave_up_is_kept_and_read_once_by_the_tracker() {
    let key = k(1, 10);
    let m = Meeting::new();
    assert_eq!(
        m.wait(Duration::from_millis(5)),
        None,
        "no answer: the asker gives up"
    );
    let mut l = Late::new();
    assert_eq!(l.begin(key, true, at(0)), Begin::Spawn);
    let delivered = m.deliver(Some("Late!App".into()));
    assert!(l.finished(key, delivered), "the tracker is told");
    assert!(!l.in_flight.contains(&key));
    assert_eq!(l.ready, [key]);
    // The next ask finds the answer without reading the window again, and uses it up.
    assert_eq!(
        l.begin(key, true, at(1)),
        Begin::Answer(Some("Late!App".into()))
    );
    assert!(
        l.answers.is_empty() && l.ready.is_empty(),
        "an answer is used once"
    );
}

#[test]
fn a_look_does_not_use_up_the_answer_the_tracker_waits_for() {
    let key = k(1, 10);
    let mut l = Late::new();
    l.in_flight.push(key);
    assert!(l.finished(key, Err(Some("A!B".into()))));
    // `window_aumid` (names, menus) looks twice: the answer stays, and the tracker is still due to read it.
    for _ in 0..2 {
        assert_eq!(
            l.begin(key, false, at(0)),
            Begin::Answer(Some("A!B".into()))
        );
    }
    assert_eq!((l.answers.len(), l.ready.clone()), (1, vec![key]));
    assert_eq!(l.begin(key, true, at(0)), Begin::Answer(Some("A!B".into())));
    assert_eq!(l.answers.len(), 0);
}

#[test]
fn a_read_that_is_under_way_for_the_process_is_not_started_again_and_answers_at_once() {
    let mut l = Late::new();
    assert_eq!(l.begin(k(1, 10), true, at(0)), Begin::Spawn);
    // Twenty windows of the same hung app: none waits, none starts a thread.
    for n in 2..22 {
        assert_eq!(l.begin(k(n, 10), true, at(0)), Begin::Slow);
    }
    assert_eq!((l.workers, l.in_flight.len()), (1, 1));
    // Another process is not held back by it.
    assert_eq!(l.begin(k(100, 11), true, at(0)), Begin::Spawn);
    // A look does not mark anything slow.
    let mut l = Late::new();
    l.in_flight.push(k(1, 10));
    assert_eq!(l.begin(k(2, 10), false, at(0)), Begin::Slow);
    assert!(l.slow.is_empty());
}

#[test]
fn workers_are_capped_and_the_extra_requests_wait_in_a_small_queue() {
    let mut l = Late::new();
    for pid in 0..MAX_WORKERS as u32 {
        assert_eq!(l.begin(k(1, pid), true, at(0)), Begin::Spawn);
    }
    assert_eq!(l.workers, MAX_WORKERS);
    for i in 0..MAX_QUEUED as u32 {
        assert_eq!(l.begin(k(2, 100 + i), true, at(0)), Begin::Queued);
    }
    assert_eq!(
        l.begin(k(3, 999), true, at(0)),
        Begin::Slow,
        "the queue is full: turned away"
    );
    assert_eq!(l.queue.len(), MAX_QUEUED);
    // A look never queues.
    assert_eq!(l.begin(k(4, 1000), false, at(0)), Begin::Slow);
    assert_eq!(l.queue.len(), MAX_QUEUED);
    // A worker that finishes takes the oldest queued request; the thread count does not grow.
    assert_eq!(l.next_job(), Some(k(2, 100)));
    assert_eq!(l.workers, MAX_WORKERS);
    // A worker that finds the queue empty ends.
    l.queue.clear();
    assert_eq!(l.next_job(), None);
    assert_eq!(l.workers, MAX_WORKERS - 1);
    assert_eq!(
        l.begin(k(5, 2000), true, at(0)),
        Begin::Spawn,
        "a free slot is used again"
    );
}

#[test]
fn a_window_that_stays_slow_is_resolved_without_its_property_store_after_two_seconds() {
    let mut l = Late::new();
    assert_eq!(l.begin(k(1, 10), true, at(0)), Begin::Spawn);
    let w = k(2, 10);
    assert_eq!(l.begin(w, true, at(0)), Begin::Slow);
    assert_eq!(l.begin(w, true, at(1999)), Begin::Slow);
    assert_eq!(l.begin(w, true, at(2000)), Begin::Fallback);
    // The fallback is taken once; the entry is gone.
    assert!(l.slow.iter().all(|s| s.key != w));
    // Even a hung read that never ends does not hold a queued window past the limit.
    for pid in 20..20 + MAX_WORKERS as u32 {
        l.begin(k(1, pid), true, at(0));
    }
    let q = k(3, 99);
    assert_eq!(l.begin(q, true, at(10)), Begin::Queued);
    assert_eq!(l.begin(q, true, at(2010)), Begin::Fallback);
    // The tracker is woken at that moment (nothing else would: a hung window sends no event).
    let mut l = Late::new();
    l.in_flight.push(k(1, 10));
    l.begin(k(2, 10), true, at(100));
    let (next, grew) = l.expire(at(600));
    assert_eq!((next, grew), (Some(Duration::from_millis(1500)), false));
    let (next, grew) = l.expire(at(2100));
    assert_eq!((next, grew, l.ready.clone()), (None, true, vec![k(2, 10)]));
    assert!(
        l.slow[0].fired,
        "a fired entry is kept for the fallback but does not wake the tracker again"
    );
    assert_eq!(l.expire(at(9000)), (None, false));
    assert!(!l.want_watcher());
}

#[test]
fn answers_and_waits_are_keyed_by_window_and_process() {
    let mut l = Late::new();
    l.in_flight.push(k(1, 10));
    assert!(l.finished(k(1, 10), Err(Some("Old!App".into()))));
    // The handle was reused by a window of another process: the old answer is not its answer.
    assert_eq!(l.begin(k(1, 11), true, at(0)), Begin::Spawn);
    assert_eq!(l.answers.len(), 1);
    assert_eq!(
        l.begin(k(1, 10), true, at(0)),
        Begin::Answer(Some("Old!App".into()))
    );
    // The same for a wait.
    let mut l = Late::new();
    l.in_flight.push(k(7, 10));
    l.begin(k(8, 10), true, at(0));
    assert_eq!(
        l.begin(k(8, 12), true, at(2500)),
        Begin::Spawn,
        "another process: no fallback from the old wait"
    );
}

#[test]
fn a_destroyed_window_leaves_nothing_behind() {
    let mut l = Late::new();
    for pid in 0..MAX_WORKERS as u32 {
        l.begin(k(1, pid), true, at(0));
    }
    l.begin(k(5, 50), true, at(0)); // queued
    l.begin(k(1, 0), true, at(0)); // slow (same process as a running read)
    l.finished(k(1, 1), Err(Some("A!B".into())));
    l.forget(5);
    l.forget(1);
    assert!(l.queue.is_empty());
    assert!(l.answers.is_empty() && l.ready.is_empty() && l.slow.is_empty());
    // The queued request's in-flight mark is gone too; the running reads end by themselves.
    assert!(!l.in_flight.contains(&k(5, 50)));
    assert!(l.in_flight.contains(&k(1, 0)));
}

#[test]
fn a_read_that_ends_wakes_the_other_windows_of_its_process_that_were_turned_away() {
    let mut l = Late::new();
    assert_eq!(l.begin(k(1, 10), true, at(0)), Begin::Spawn);
    assert_eq!(l.begin(k(2, 10), true, at(0)), Begin::Slow);
    assert_eq!(l.begin(k(3, 10), true, at(0)), Begin::Slow);
    // The first answered in time (its asker was still waiting): the others ask for themselves now.
    assert!(l.finished(k(1, 10), Ok(())));
    assert_eq!(l.ready, [k(2, 10), k(3, 10)]);
}

#[test]
fn the_real_answer_of_a_window_resolved_by_the_fallback_is_read_again() {
    let mut l = Late::new();
    assert_eq!(l.begin(k(1, 10), true, at(0)), Begin::Spawn);
    let w = k(2, 10);
    assert_eq!(l.begin(w, true, at(0)), Begin::Slow);
    assert_eq!(l.begin(w, true, at(2000)), Begin::Fallback);
    assert_eq!(l.fallbacks, [w]);
    // The hung read ends with its answer for its own window; the fallback window was never read itself.
    assert!(l.finished(k(1, 10), Err(Some("Real!App".into()))));
    assert_eq!(
        l.take_ready(),
        [(1, false)],
        "no fallback in play for window 1"
    );
    // A fallback window whose own read ends: its answer is kept, and the tracker is told to read it without
    // the identity it has.
    let mut l = Late::new();
    l.in_flight.push(w);
    l.fallbacks.push(w);
    assert!(l.finished(w, Err(Some("Real!App".into()))));
    assert_eq!(l.take_ready(), [(2, true)]);
    assert!(l.fallbacks.is_empty(), "corrected once");
    // The next ask finds the answer.
    assert_eq!(
        l.begin(w, true, at(1)),
        Begin::Answer(Some("Real!App".into()))
    );
    // A destroyed window is forgotten with its flag.
    l.mark_fallback(w);
    l.forget(2);
    assert!(l.fallbacks.is_empty());
}

#[test]
fn a_look_that_reads_a_window_the_tracker_was_turned_away_from_leaves_it_owed_a_turn() {
    let mut l = Late::new();
    for pid in 0..MAX_WORKERS as u32 {
        assert_eq!(l.begin(k(1, pid), true, at(0)), Begin::Spawn);
    }
    for i in 0..MAX_QUEUED as u32 {
        assert_eq!(l.begin(k(2, 100 + i), true, at(0)), Begin::Queued);
    }
    let x = k(3, 999);
    assert_eq!(
        l.begin(x, true, at(0)),
        Begin::Slow,
        "queue full: turned away, marked slow"
    );
    assert!(l.slow.iter().any(|s| s.key == x) && !l.in_flight.contains(&x));
    // A worker is free later; a look (top bar, menu) takes it for the window.
    l.queue.clear();
    assert_eq!(l.next_job(), None);
    assert_eq!(l.begin(x, false, at(10)), Begin::Spawn);
    // The look waited and got the answer (`Ok`): the slow entry is gone, the tracker must still be woken.
    assert!(l.finished(x, Ok(())));
    assert_eq!(l.ready, [x]);
    assert!(l.slow.iter().all(|s| s.key != x));
    // A look that was not waiting for a window the tracker never saw does not add one.
    let mut l = Late::new();
    l.in_flight.push(k(5, 1));
    assert!(!l.finished(k(5, 1), Ok(())));
    assert!(l.ready.is_empty());
}

#[test]
fn a_sibling_that_is_woken_starts_its_wait_again() {
    let mut l = Late::new();
    assert_eq!(l.begin(k(1, 10), true, at(0)), Begin::Spawn);
    let w = k(2, 10);
    assert_eq!(l.begin(w, true, at(0)), Begin::Slow);
    // The first read ends at 1.9 s: the sibling asks for itself, and its old time is not kept.
    assert!(l.finished(k(1, 10), Ok(())));
    assert_eq!(l.ready, [w]);
    assert!(l.slow.is_empty());
    // Its re-read times out: the wait starts now (at 1.9 s), so the fallback is not due at 2 s.
    l.in_flight.push(w);
    assert_eq!(l.begin(w, true, at(1900)), Begin::Slow);
    assert_eq!(l.begin(w, true, at(2000)), Begin::Slow);
    assert_eq!(l.begin(w, true, at(3900)), Begin::Fallback);
}

#[test]
fn a_worker_whose_read_panics_settles_the_request_and_keeps_its_slot() {
    let key = k(0x7E57_0010, 4_000_001);
    let meeting = Arc::new(Meeting::new());
    {
        let mut l = late();
        l.in_flight.push(key);
        l.workers += 1;
    }
    let before = late().workers;
    worker_loop((key, meeting.clone()), |_| panic!("a handler that blew up"));
    // The asker gets "no answer", the request is not in flight, the worker ended and is not counted.
    assert_eq!(meeting.wait(Duration::from_millis(10)), Some(None));
    let l = late();
    assert!(!l.in_flight.contains(&key));
    assert!(l.workers < before);
}

#[test]
fn the_answer_for_a_window_that_closed_is_not_kept() {
    // Not a window: `IsWindow` fails, so nothing is kept and nobody is told.
    let key = k(0x7E57_0020, 4_000_002);
    late().in_flight.push(key);
    finish(key, &Meeting::abandoned(), Some("A!B".into()));
    let l = late();
    assert!(!l.in_flight.contains(&key));
    assert!(l.answers.iter().all(|(k, _)| *k != key) && !l.ready.contains(&key));
}
