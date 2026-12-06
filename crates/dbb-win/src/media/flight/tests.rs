use super::*;

fn later(t: Instant, secs: u64) -> Instant {
    t + Duration::from_secs(secs)
}

#[test]
fn a_burst_runs_one_request_and_asks_once_more() {
    let t0 = Instant::now();
    let mut f = Flight::default();
    let first = f.begin(t0).expect("the first ask starts");
    assert!(f.busy());
    for _ in 0..5 {
        assert_eq!(
            f.begin(t0),
            None,
            "an ask during a flight only marks it dirty"
        );
    }
    assert_eq!(f.finish(first), Finish::Again);
    let second = f.begin(t0).expect("the repeat starts");
    assert_ne!(first, second);
    assert_eq!(
        f.finish(second),
        Finish::Done,
        "no ask meanwhile: nothing more"
    );
    assert!(!f.busy());
}

/// Events arrive faster than answers: before every answer another event came. Each request still ends in an answer that
/// is applied (the old rule applied only the newest, so a session under a steady stream was never read).
#[test]
fn a_steady_stream_of_events_still_gets_every_answer_applied() {
    let t0 = Instant::now();
    let mut f = Flight::default();
    let mut running = f.begin(t0);
    let mut applied = 0;
    for _ in 0..50 {
        assert_eq!(f.begin(t0), None, "the event of this round");
        let seq = running.take().expect("a request is in flight");
        match f.finish(seq) {
            Finish::Again => {
                applied += 1;
                running = f.begin(t0);
            }
            other => panic!("expected another round, got {other:?}"),
        }
    }
    assert_eq!(applied, 50);
    let last = running.expect("the last request runs");
    assert_eq!(f.finish(last), Finish::Done);
}

#[test]
fn a_request_that_never_answers_is_taken_over_after_the_stall() {
    let t0 = Instant::now();
    let mut f = Flight::default();
    let hung = f.begin(t0).unwrap();
    assert_eq!(f.begin(later(t0, 9)), None, "still waiting at 9 s");
    let fresh = f.begin(later(t0, 10)).expect("a new request at 10 s");
    assert_ne!(hung, fresh);
    assert_eq!(
        f.finish(hung),
        Finish::Stale,
        "the old one's answer is dropped"
    );
    assert!(f.busy(), "and it does not end the new request");
    assert_eq!(f.finish(fresh), Finish::Done);
}

#[test]
fn an_answer_of_a_reset_flight_is_stale_and_the_next_ask_starts_at_once() {
    let t0 = Instant::now();
    let mut f = Flight::default();
    let old = f.begin(t0).unwrap();
    f.reset();
    assert!(!f.busy());
    assert_eq!(f.finish(old), Finish::Stale);
    assert!(f.begin(t0).is_some());
}

#[test]
fn a_request_that_could_not_start_frees_the_flight() {
    let t0 = Instant::now();
    let mut f = Flight::default();
    let seq = f.begin(t0).unwrap();
    assert_eq!(f.finish(seq), Finish::Done);
    assert_eq!(f.finish(seq), Finish::Stale, "an answer counts once");
    assert!(f.begin(t0).is_some());
}
