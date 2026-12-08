use super::*;
use std::time::Duration;

fn at(t0: Instant, ms: u64) -> Instant {
    t0 + Duration::from_millis(ms)
}

#[test]
fn an_event_is_stamped_from_the_open_and_from_win_up() {
    let t0 = Instant::now();
    let t = Timeline::new(t0, Some(20));
    assert_eq!(
        t.event("foreground", at(t0, 30)),
        "trace: launcher open +30.0 ms (50.0 ms after Win up): foreground"
    );
    let click = Timeline::new(t0, None);
    assert_eq!(
        click.event("first paint", at(t0, 12)),
        "trace: launcher open +12.0 ms: first paint"
    );
}

#[test]
fn a_keystroke_is_timed_to_the_next_draw_once() {
    let t0 = Instant::now();
    let mut t = Timeline::new(t0, None);
    assert_eq!(
        t.drawn(at(t0, 5)),
        None,
        "a draw with no key waiting says nothing"
    );
    t.input(at(t0, 10));
    t.input(at(t0, 12));
    let line = t.drawn(at(t0, 18)).unwrap();
    assert!(
        line.contains("8.0 ms"),
        "from the first key that waited: {line}"
    );
    assert_eq!(t.drawn(at(t0, 30)), None, "once");
}

#[test]
fn the_sessions_of_an_open_are_counted_and_summed_up_at_the_close() {
    let t0 = Instant::now();
    let mut t = Timeline::new(t0, None);
    assert!(t.session(at(t0, 3)).contains("capture session 1 started"));
    assert!(t.session(at(t0, 90)).contains("capture session 2 started"));
    let line = t.closed(at(t0, 200));
    assert!(line.contains("200.0 ms"), "{line}");
    assert!(line.ends_with("life: 2"), "{line}");
}

#[test]
fn the_liquid_hand_over_is_told_once_per_open() {
    let t0 = Instant::now();
    let mut t = Timeline::new(t0, Some(10));
    let line = t.liquid(at(t0, 550), 1, 0).unwrap();
    assert!(line.contains("+550.0 ms (560.0 ms after Win up)"), "{line}");
    assert!(line.contains("1 sessions made, 0 source reuses"), "{line}");
    assert_eq!(t.liquid(at(t0, 900), 1, 0), None);
}

#[test]
fn without_the_variable_nothing_is_kept() {
    // Tracing is off in tests: no open begins, so no timeline is left to answer a later call.
    begin(Some(1));
    session();
    input();
    drawn();
    liquid(1, 0);
    end();
    files_asked(1);
    files_answered(1);
    assert!(OPEN.lock().unwrap().is_none());
    assert!(FILES.lock().unwrap().is_none());
}
