use super::*;

#[test]
fn the_relayout_retry_backs_off_then_stops_and_a_success_starts_it_over() {
    use RelayoutStep::{Probe, Retry, Wait};
    let mut b = RelayoutBackoff::default();
    let hwnd = || Some(0x40);
    for ms in [1000, 2000, 4000, 8000, 16_000, 30_000] {
        assert_eq!(
            b.next_step(|| panic!("explorer is not looked up while the ladder runs")),
            Retry(ms)
        );
    }
    assert_eq!(
        b.next_step(hwnd),
        Probe {
            explorer: 0x40,
            generation: 0
        },
        "used up: one probe"
    );
    assert_eq!(b.next_step(|| panic!("one probe at a time")), Wait);
    assert_eq!(b.next_step(hwnd), Wait);
    b.reset();
    assert_eq!(b.next_step(hwnd), Retry(1000));
    assert_eq!(b.next_step(hwnd), Retry(2000));
}

#[test]
fn the_probe_is_armed_once_and_its_answer_starts_the_ladder_over() {
    use RelayoutStep::{Probe, Retry, Wait};
    let mut b = RelayoutBackoff::default();
    for _ in 0..RELAYOUT_STEPS_MS.len() {
        b.next_step(|| None);
    }
    // Explorer has no taskbar window: `TaskbarCreated` covers it, nothing is sent or remembered.
    assert_eq!(b.next_step(|| None), Wait);
    assert_eq!(
        b.next_step(|| Some(7)),
        Probe {
            explorer: 7,
            generation: 0
        }
    );
    assert_eq!(b.next_step(|| Some(7)), Wait);
    // An answer that is not for the probe that is out changes nothing.
    assert!(!b.answered(5));
    assert_eq!(b.next_step(|| Some(7)), Wait);
    // Explorer recovered: relayout, ladder reset.
    assert!(b.answered(0));
    assert!(!b.answered(0), "an answer counts once");
    assert_eq!(b.next_step(|| None), Retry(1000));
    // The probe was answered but the calls still fail: the ladder runs once more, then no second probe round.
    for _ in 1..RELAYOUT_STEPS_MS.len() {
        b.next_step(|| None);
    }
    assert_eq!(b.next_step(|| panic!("no second probe round")), Wait);
    assert_eq!(b.next_step(|| Some(7)), Wait);
    // A layout that went through (or a new explorer) allows one probe round again.
    b.reset();
    for _ in 0..RELAYOUT_STEPS_MS.len() {
        b.next_step(|| None);
    }
    assert_eq!(
        b.next_step(|| Some(7)),
        Probe {
            explorer: 7,
            generation: 0
        }
    );
}

#[test]
fn a_layout_that_went_through_forgets_a_probe_that_is_still_out() {
    use RelayoutStep::{Probe, Retry};
    let mut b = RelayoutBackoff::default();
    for _ in 0..RELAYOUT_STEPS_MS.len() {
        b.next_step(|| None);
    }
    assert_eq!(
        b.next_step(|| Some(7)),
        Probe {
            explorer: 7,
            generation: 0
        }
    );
    b.reset();
    assert!(!b.answered(0), "its answer is ignored");
    assert_eq!(b.next_step(|| None), Retry(1000));
}

#[test]
fn a_late_answer_of_a_probe_forgotten_by_a_reset_does_not_count_for_the_next_probe() {
    use RelayoutStep::Probe;
    let mut b = RelayoutBackoff::default();
    for _ in 0..RELAYOUT_STEPS_MS.len() {
        b.next_step(|| None);
    }
    assert_eq!(
        b.next_step(|| Some(7)),
        Probe {
            explorer: 7,
            generation: 0
        }
    );
    b.reset();
    for _ in 0..RELAYOUT_STEPS_MS.len() {
        b.next_step(|| None);
    }
    assert_eq!(
        b.next_step(|| Some(7)),
        Probe {
            explorer: 7,
            generation: 1
        },
        "a new generation"
    );
    assert!(!b.answered(0), "the old probe's answer");
    assert!(b.answered(1), "the new probe's own answer");
}

#[test]
fn a_new_explorer_forgets_the_probe_and_ignores_its_late_answer() {
    use RelayoutStep::{Probe, Retry};
    let mut b = RelayoutBackoff::default();
    for _ in 0..RELAYOUT_STEPS_MS.len() {
        b.next_step(|| None);
    }
    assert_eq!(
        b.next_step(|| Some(7)),
        Probe {
            explorer: 7,
            generation: 0
        }
    );
    b.restart();
    assert!(!b.answered(0), "the old explorer's probe");
    assert_eq!(b.next_step(|| None), Retry(1000));
    for _ in 1..RELAYOUT_STEPS_MS.len() {
        b.next_step(|| None);
    }
    assert_eq!(
        b.next_step(|| Some(9)),
        Probe {
            explorer: 9,
            generation: 1
        }
    );
    // A failed send leaves no probe out: the next stall sends again.
    b.probe_failed();
    assert_eq!(
        b.next_step(|| Some(9)),
        Probe {
            explorer: 9,
            generation: 1
        }
    );
}

#[test]
fn after_one_bar_gets_no_answer_the_rest_of_the_pass_calls_nothing() {
    let mut calls = Vec::new();
    let mut stall = Stall::default();
    for (i, answers) in [true, false, true, true].into_iter().enumerate() {
        stall.run(|| {
            calls.push(i);
            !answers // explorer did not answer the second bar
        });
    }
    assert_eq!(
        calls,
        [0, 1],
        "the third and fourth bar never call explorer"
    );
    assert!(stall.stalled());

    let mut calls = 0;
    let mut ok = Stall::default();
    for _ in 0..3 {
        ok.run(|| {
            calls += 1;
            false
        });
    }
    assert_eq!((calls, ok.stalled()), (3, false));

    // The first layout resumes a stall of an earlier step.
    let mut calls = 0;
    let mut resumed = Stall::new(true);
    resumed.run(|| {
        calls += 1;
        false
    });
    assert_eq!((calls, resumed.stalled()), (0, true));
}

#[test]
fn a_bar_that_does_not_reserve_is_laid_out_even_when_the_pass_stalled() {
    let mut calls = Vec::new();
    let mut stall = Stall::default();
    // (reserves, explorer answered)
    for (i, (reserves, answers)) in [(true, false), (false, true), (true, true), (false, true)]
        .into_iter()
        .enumerate()
    {
        stall.run_for(reserves, || {
            calls.push(i);
            !answers
        });
    }
    assert_eq!(
        calls,
        [0, 1, 3],
        "the reserving bar after the stall waits; the overlay docks are drawn"
    );
    assert!(stall.stalled());

    // A bar that does not reserve does not stall the others, and a resumed stall still lets it through.
    let mut calls = 0;
    let mut stall = Stall::new(true);
    stall.run_for(false, || {
        calls += 1;
        false
    });
    assert_eq!((calls, stall.stalled()), (1, true));
    let mut free = Stall::default();
    free.run_for(false, || false);
    free.run_for(true, || {
        calls += 1;
        false
    });
    assert_eq!((calls, free.stalled()), (2, false));
}
