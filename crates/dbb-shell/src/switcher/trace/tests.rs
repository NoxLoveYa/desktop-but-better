use super::*;

fn trace() -> Trace {
    Trace {
        id: 12,
        open_tick: 1000,
        age_ms: 4,
        windows: 5,
        front: 0x10,
        ..Trace::default()
    }
}

#[test]
fn a_quick_tap_line_says_who_was_switched_to_and_how_long_the_tap_took() {
    let mut t = trace();
    t.commit_tick = Some(1038);
    t.end = Some(End::Switched {
        hwnd: 0x20,
        index: 1,
        how: Activation::Held,
        way: Some(Way::Plain),
    });
    let line = t.line(CloseReason::Content);
    assert!(
        line.contains("session 12 switched to 0x20 (entry 2/5)"),
        "{line}"
    );
    assert!(line.contains("Held, activation Plain"), "{line}");
    assert!(line.contains("Alt released 38 ms after Tab"), "{line}");
    assert!(line.contains("glass never shown"), "{line}");
    assert!(line.contains("UI took Open after 4 ms"), "{line}");
}

#[test]
fn a_refused_raise_puts_its_steps_in_the_line() {
    let mut t = trace();
    t.raise = "front before 0x5 pid 9 (ours); plain refused (error 0)".into();
    t.end = Some(End::Switched {
        hwnd: 0x20,
        index: 1,
        how: Activation::Held,
        way: Some(Way::Failed),
    });
    let line = t.line(CloseReason::Content);
    assert!(
        line.contains(
            "activation Failed [front before 0x5 pid 9 (ours); plain refused (error 0)]; front"
        ),
        "{line}"
    );
    // A switch that called nothing has no steps to show.
    t.raise.clear();
    assert!(!t.line(CloseReason::Content).contains('['));
}

#[test]
fn a_session_that_ended_without_the_hook_says_so() {
    let line = trace().line(CloseReason::Dismissed);
    assert!(line.contains("closed without a switch"), "{line}");
    assert!(line.contains("no Alt release from the hook"), "{line}");
}

#[test]
fn the_tap_time_survives_the_tick_wrapping() {
    let mut t = trace();
    t.open_tick = u32::MAX - 10;
    t.commit_tick = Some(29);
    assert_eq!(t.tap_ms(), Some(40));
}

#[test]
fn a_commit_far_from_the_open_is_not_a_tap_time() {
    let mut t = trace();
    t.commit_tick = Some(t.open_tick.wrapping_sub(5));
    assert_eq!(t.tap_ms(), None);
}

#[test]
fn the_keys_sent_over_a_fullscreen_app_are_in_the_line_only_when_there_were_some() {
    let mut t = trace();
    t.end = Some(End::Cancelled);
    assert!(!t.line(CloseReason::Content).contains("mask keys"));
    t.masks = Report {
        hook: 1,
        ui: 1,
        after: Some(true),
    };
    let line = t.line(CloseReason::Content);
    assert!(
        line.contains(
            "UI took Open after 4 ms, mask keys over a fullscreen app: 2 (hook 1, ui 1), fg after mask: taken, closed"
        ),
        "{line}"
    );
}

#[test]
fn a_cancel_and_a_nothing_to_do_switch_are_named() {
    let mut t = trace();
    t.end = Some(End::Cancelled);
    assert!(t.line(CloseReason::Content).contains("cancelled"));
    t.end = Some(End::Switched {
        hwnd: 0x10,
        index: 0,
        how: Activation::Nothing,
        way: None,
    });
    let line = t.line(CloseReason::Content);
    assert!(line.contains("Nothing, activation -"), "{line}");
}
