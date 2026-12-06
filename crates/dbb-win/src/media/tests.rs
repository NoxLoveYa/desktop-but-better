use super::*;
use std::sync::atomic::AtomicU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The service is one per process: the tests that start or stop it run one at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

#[test]
fn nothing_is_sent_while_the_service_does_not_run() {
    let _one = lock(&ONE_AT_A_TIME);
    stop();
    command(1, Command::PlayPause);
    set_shown(Some(1));
    set_timeline_wanted(true);
    set_cover_px(Some(40), Some(272));
    refresh();
    assert_eq!(state(), State::default());
    assert!(!running());
}

/// Starts the real worker (read only: no command is sent), waits for its first answer and stops it. Works without any
/// player too: the manager answers with an empty list. Prints nothing and asks for nothing.
#[test]
fn the_service_reads_the_sessions_and_stops_cleanly() {
    let _one = lock(&ONE_AT_A_TIME);
    let count = Arc::new(AtomicU32::new(0));
    let seen = count.clone();
    start(move || {
        seen.fetch_add(1, Ordering::SeqCst);
    })
    .expect("the worker starts");
    assert!(running());
    assert!(start(|| {}).is_ok(), "a second start changes nothing");
    let begun = Instant::now();
    while count.load(Ordering::SeqCst) == 0 && begun.elapsed() < Duration::from_millis(3000) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let s = state();
    if s.available {
        let mut ids: Vec<u64> = s.sessions.iter().map(|x| x.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), s.sessions.len(), "ids are unique: {s:?}");
        assert!(s
            .sessions
            .iter()
            .all(|x| x.status != Status::Closed && x.title.chars().count() <= 512));
        assert!(s.system_current.is_none_or(|id| s.session(id).is_some()));
    }
    stop();
    assert!(!running());
    assert_eq!(state(), State::default());
}

#[test]
fn a_worker_that_ended_is_started_again() {
    let _one = lock(&ONE_AT_A_TIME);
    stop();
    start(|| {}).expect("the worker starts");
    // Make the running worker look finished: its end is what `start` looks for.
    let (finished, done) = channel::<()>();
    drop(finished);
    lock(&SERVICE).as_mut().unwrap().done = done;
    let before = GENERATION.load(Ordering::SeqCst);
    start(|| {}).expect("starts again");
    assert!(
        GENERATION.load(Ordering::SeqCst) > before,
        "a new worker, a new generation"
    );
    assert!(running());
    stop();
    assert!(!running());
}
