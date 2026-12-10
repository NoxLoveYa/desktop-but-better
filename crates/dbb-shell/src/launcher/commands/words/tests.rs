use super::*;

fn list(names: &[&str]) -> Arc<RunWords> {
    Arc::new(RunWords::new(names.iter().map(|n| (*n).to_owned())))
}

#[test]
fn one_read_at_a_time_and_a_fresh_list_is_reused() {
    let t0 = Instant::now();
    let mut c = Cache::default();
    let token = c.ask(t0).expect("the first ask reads");
    assert_eq!(c.ask(t0), None, "a read is on its way");
    assert!(c.answered(token, list(&["notepad"]), t0));
    assert_eq!(
        c.ask(t0 + Duration::from_secs(599)),
        None,
        "younger than ten minutes"
    );
    assert_eq!(c.words().unwrap().len(), 1);
    assert!(c.ask(t0 + MAX_AGE).is_some(), "ten minutes old: read again");
    assert_eq!(
        c.words().unwrap().len(),
        1,
        "the old list serves until the new one comes"
    );
}

#[test]
fn a_stale_answer_is_dropped() {
    let t0 = Instant::now();
    let mut c = Cache::default();
    let token = c.ask(t0).unwrap();
    assert!(!c.answered(token + 1, list(&["x"]), t0));
    assert!(c.words().is_none());
    c.environment_changed();
    assert!(
        !c.answered(token, list(&["x"]), t0),
        "the environment changed meanwhile"
    );
    assert!(c.ask(t0).is_some(), "a new read may start after the change");
}

#[test]
fn a_change_of_the_environment_drops_the_list() {
    let t0 = Instant::now();
    let mut c = Cache::default();
    let token = c.ask(t0).unwrap();
    c.answered(token, list(&["notepad"]), t0);
    c.environment_changed();
    assert!(c.words().is_none());
    assert!(c.ask(t0).is_some());
}

#[test]
fn an_empty_answer_or_a_worker_that_did_not_start_is_asked_again() {
    let t0 = Instant::now();
    let mut c = Cache::default();
    let token = c.ask(t0).unwrap();
    assert!(c.answered(token, list(&[]), t0));
    assert!(c.ask(t0).is_some(), "an empty list is not kept as fresh");
    c.not_started();
    assert!(c.ask(t0).is_some(), "no answer was coming");
}

#[test]
fn a_list_older_than_ten_minutes_goes_when_the_panel_closes() {
    let t0 = Instant::now();
    let mut c = Cache::default();
    let token = c.ask(t0).unwrap();
    c.answered(token, list(&["notepad"]), t0);
    c.panel_closed(t0 + MAX_AGE - Duration::from_secs(1));
    assert!(c.words().is_some(), "younger: kept for the next open");
    c.panel_closed(t0 + MAX_AGE);
    assert!(c.words().is_none(), "ten minutes old: dropped");
    assert!(c.ask(t0 + MAX_AGE).is_some(), "the next open reads again");
}

#[test]
fn an_empty_list_goes_when_the_panel_closes_and_a_missing_one_stays_missing() {
    let t0 = Instant::now();
    let mut c = Cache::default();
    c.panel_closed(t0);
    assert!(c.words().is_none());
    let token = c.ask(t0).unwrap();
    c.answered(token, list(&[]), t0);
    assert!(c.words().is_some(), "held until the panel closes");
    c.panel_closed(t0);
    assert!(c.words().is_none());
}
