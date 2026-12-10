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
fn no_job_is_lost_when_sends_race_the_exit() {
    // Every send either lands in the queue of a thread that serves it, or comes back as `Err`: counted over many races.
    for _ in 0..200 {
        let (out, inbox) = channel();
        let served = std::thread::spawn(move || {
            let mut n = 0;
            while inbox.next(Duration::from_millis(1)).is_some() {
                n += 1;
            }
            n
        });
        std::thread::sleep(Duration::from_millis(1));
        let sent = (0..3).filter(|i| out.send(*i).is_ok()).count();
        assert_eq!(served.join().unwrap(), sent);
    }
}
