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

#[test]
fn the_replay_warning_is_logged_once_a_minute_with_the_messages_held_back() {
    let t0 = Instant::now();
    let mut t = Throttle::default();
    assert_eq!(t.admit(t0, 3), Some(3), "the first one is logged");
    assert_eq!(t.admit(t0 + Duration::from_secs(1), 2), None);
    assert_eq!(t.admit(t0 + Duration::from_secs(59), 4), None);
    assert_eq!(
        t.admit(t0 + Duration::from_secs(60), 1),
        Some(1 + 2 + 4),
        "after a minute: this one and the ones held back"
    );
    assert_eq!(
        t.admit(t0 + Duration::from_secs(61), 1),
        None,
        "the minute starts again at the last logged line"
    );
}
