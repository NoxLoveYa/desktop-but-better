use super::*;

const SHORT: Duration = Duration::from_millis(20);

#[test]
fn a_job_that_comes_in_time_is_taken() {
    let (out, inbox) = channel();
    out.send(7).unwrap();
    assert_eq!(inbox.next(SHORT), Some(7));
    assert!(out.is_running());
}

#[test]
fn the_thread_ends_after_the_idle_time_and_the_gate_closes() {
    let (out, inbox) = channel::<u32>();
    assert!(out.is_running());
    assert_eq!(inbox.next(SHORT), None);
    assert!(!out.is_running());
}

#[test]
fn a_send_after_the_exit_comes_back_to_the_caller() {
    let (out, inbox) = channel();
    assert_eq!(inbox.next(SHORT), None::<&str>);
    assert_eq!(
        out.send("job"),
        Err("job"),
        "the job is handed back, not lost"
    );
}

#[test]
fn a_job_sent_while_the_thread_waits_wakes_it() {
    let (out, inbox) = channel();
    let waiter = std::thread::spawn(move || inbox.next(Duration::from_secs(10)));
    out.send(3).unwrap();
    assert_eq!(waiter.join().unwrap(), Some(3));
}

#[test]
fn dropping_the_outbox_ends_the_thread_at_once() {
    let (out, inbox) = channel::<u32>();
    drop(out);
    let begun = std::time::Instant::now();
    assert_eq!(inbox.next(Duration::from_secs(10)), None);
    assert!(begun.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_queued_job_is_served_before_the_exit() {
    let (out, inbox) = channel();
    out.send(1).unwrap();
    out.send(2).unwrap();
    assert_eq!(inbox.next(SHORT), Some(1));
    assert_eq!(inbox.next(SHORT), Some(2));
    assert_eq!(inbox.next(SHORT), None);
    assert_eq!(out.send(3), Err(3));
}

#[test]
fn a_job_that_lands_while_the_gate_is_held_is_served_not_dropped() {
    let (out, inbox) = channel();
    {
        // The exit's moment: the gate is locked. A job put in the queue now has to be served, not lost.
        let _held = open(&out.gate);
        out.jobs.send(1).unwrap();
        assert_eq!(inbox.next(Duration::ZERO), Some(1));
    }
    assert!(out.is_running(), "a served job leaves the gate open");
    assert_eq!(inbox.next(Duration::ZERO), None);
    assert!(!out.is_running(), "the empty queue closes it");
    assert_eq!(out.send(2), Err(2));
}

#[test]
fn a_dead_thread_closes_the_gate_so_the_next_request_starts_another() {
    let (out, inbox) = channel();
    // A worker that panicked dropped its inbox without closing the gate.
    drop(inbox);
    assert!(out.is_running(), "nothing has noticed yet");
    assert_eq!(out.send(1), Err(1), "the job comes back");
    assert!(!out.is_running(), "and the owner sees an ended thread");
}
