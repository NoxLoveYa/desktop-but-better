use super::*;

#[test]
fn other_input_since_stops_the_ladder_after_the_plain_call() {
    let mut os = Fake::new();
    os.attach_works = true;
    os.attached_takes = true;
    let mut r = req();
    r.entitled = false;
    let done = run(&mut os, &r);
    assert_eq!(done.way, Way::Failed);
    assert_eq!(
        done.steps,
        [Step::Plain { error: Some(5) }, Step::NotEntitled]
    );
    assert_eq!(os.attach_calls, 0);
    assert!(!os.calls.contains(&"inject".to_string()));
    assert!(!os.calls.iter().any(|c| c.starts_with("raise")));
}

#[test]
fn typing_during_the_attach_step_keeps_the_keys_and_the_raise_back() {
    let mut os = Fake::new();
    os.attach_works = true;
    // Entitled at the start of step 2, not any more before the keys.
    os.entitled = vec![true, false];
    let done = run(&mut os, &req());
    assert_eq!(done.way, Way::Failed);
    assert_eq!(done.steps.last(), Some(&Step::NotEntitled));
    assert!(!os.calls.contains(&"inject".to_string()));
    assert!(!os.calls.iter().any(|c| c.starts_with("raise")));
}

#[test]
fn a_hung_thread_is_never_joined_but_the_keys_still_go() {
    let mut os = Fake::new();
    os.front_hung = true;
    os.inject_takes = true;
    let done = run(&mut os, &req());
    assert_eq!(os.attach_calls, 0);
    assert_eq!(done.steps[1], Step::NoJoin(Skip::FrontHung));
    assert_eq!(done.way, Way::Injected);

    let mut os = Fake::new();
    os.target_hung = true;
    let done = run(&mut os, &req());
    assert_eq!(done.steps[1], Step::NoJoin(Skip::TargetHung));
    assert_eq!(os.attach_calls, 0);
}

#[test]
fn every_attach_is_detached_on_every_path() {
    for attach_works in [false, true] {
        for attached_takes in [false, true] {
            for inject_takes in [false, true] {
                for front_thread in [0, OURS, FRONT_THREAD] {
                    for late_by in [0, 4, 40] {
                        let mut os = Fake::new();
                        os.attach_works = attach_works;
                        os.attached_takes = attached_takes;
                        os.inject_takes = inject_takes;
                        os.front_thread = front_thread;
                        os.late_by = late_by;
                        run(&mut os, &req());
                        assert_eq!(
                            os.attach_calls, os.detach_calls,
                            "{attach_works} {attached_takes} {inject_takes} {front_thread} {late_by}"
                        );
                        assert!(os.attached.is_empty(), "still attached: {:?}", os.calls);
                    }
                }
            }
        }
    }
}

#[test]
fn a_detach_is_made_even_when_a_call_panics_between() {
    struct Panics(Fake);
    impl Os for Panics {
        fn foreground(&mut self) -> Hwnd {
            self.0.foreground()
        }
        fn current_thread(&mut self) -> u32 {
            self.0.current_thread()
        }
        fn thread_of(&mut self, w: Hwnd) -> u32 {
            self.0.thread_of(w)
        }
        fn hung(&mut self, w: Hwnd) -> bool {
            self.0.hung(w)
        }
        fn minimized(&mut self, w: Hwnd) -> bool {
            self.0.minimized(w)
        }
        fn own(&mut self, w: Hwnd) -> bool {
            self.0.own(w)
        }
        fn restore(&mut self, w: Hwnd, activate: bool) -> bool {
            self.0.restore(w, activate)
        }
        fn set_foreground(&mut self, w: Hwnd) -> Result<(), u32> {
            if self.0.attached.is_empty() {
                self.0.set_foreground(w)
            } else {
                panic!("a call died while attached")
            }
        }
        fn attach(&mut self, other: u32) -> bool {
            self.0.attach(other)
        }
        fn detach(&mut self, other: u32) -> bool {
            self.0.detach(other)
        }
        fn to_top(&mut self, w: Hwnd) {
            self.0.to_top(w)
        }
        fn inject(&mut self, alt_held: bool) -> bool {
            self.0.inject(alt_held)
        }
        fn raise_top(&mut self, w: Hwnd) -> bool {
            self.0.raise_top(w)
        }
        fn entitled(&mut self) -> bool {
            self.0.entitled()
        }
        fn pause(&mut self) {
            self.0.pause()
        }
    }
    let mut inner = Fake::new();
    inner.attach_works = true;
    let mut os = Panics(inner);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&mut os, &req())));
    assert!(result.is_err());
    assert_eq!(os.0.attach_calls, os.0.detach_calls);
    assert!(os.0.attached.is_empty());
}

#[test]
fn the_wait_after_a_step_is_bounded_and_ends_when_the_foreground_comes() {
    // Comes after 3 pauses: taken, with exactly 3 pauses.
    let mut os = Fake::new();
    os.attach_works = true;
    os.attached_takes = true;
    os.late_by = 3;
    let r = run(&mut os, &req());
    assert_eq!(r.way, Way::Attached);
    assert_eq!(os.pauses, 3);
    // Never comes: both steps wait their full ticks, and no more.
    let mut os = Fake::new();
    os.attach_works = true;
    os.attached_takes = true;
    os.inject_takes = true;
    os.late_by = WAIT_TICKS + 1;
    let r = run(&mut os, &req());
    assert_eq!(r.way, Way::Raised);
    assert_eq!(
        os.pauses,
        2 * WAIT_TICKS,
        "two steps, {WAIT_TICKS} pauses each"
    );
}

#[test]
fn a_thread_that_must_not_wait_never_pauses() {
    let mut os = Fake::new();
    os.attach_works = true;
    os.attached_takes = true;
    os.inject_takes = true;
    os.late_by = 2;
    let mut r = req();
    r.waits = 0;
    let done = run(&mut os, &r);
    assert_eq!(os.pauses, 0);
    assert_eq!(
        done.way,
        Way::Raised,
        "the foreground is not there yet at the single check"
    );
}

#[test]
fn the_two_halves_make_the_whole() {
    let build = || {
        let mut os = Fake::new();
        os.attach_works = true;
        os.inject_takes = true;
        os
    };
    let mut whole = build();
    let a = run(&mut whole, &req());
    let mut split = build();
    let begun = first(&mut split, &req());
    assert_eq!(begun.way, Way::Failed, "not final");
    assert_eq!(begun.steps.len(), 1, "only the plain call so far");
    let b = finish(&mut split, &req(), begun);
    assert_eq!(a, b);
    assert_eq!(whole.calls, split.calls);
    // A first half that took the foreground ends it: the second changes nothing.
    let mut os = Fake::new();
    os.plain_works = true;
    let done = first(&mut os, &req());
    assert_eq!(finish(&mut os, &req(), done.clone()), done);
}

#[test]
fn join_choice_follows_who_is_in_front() {
    // Another program in front, a game included: its thread.
    assert_eq!(
        join_choice(3, (7, false, false), (9, false, false)),
        Ok((Join::Front, 7))
    );
    // The target's own thread in front: one join covers both.
    assert_eq!(
        join_choice(3, (9, false, false), (9, false, false)),
        Ok((Join::Front, 9))
    );
    // Nobody, or ourselves: the target's.
    assert_eq!(
        join_choice(3, (0, false, false), (9, false, false)),
        Ok((Join::Target, 9))
    );
    assert_eq!(
        join_choice(3, (3, false, false), (9, false, false)),
        Ok((Join::Target, 9))
    );
    // A window of this process in front, on another thread than the one that runs the ladder (the UI thread's overlay,
    // seen from the ladder's own thread): not another program.
    assert_eq!(
        join_choice(3, (5, false, true), (9, false, false)),
        Ok((Join::Target, 9))
    );
    // Nothing to join.
    assert_eq!(
        join_choice(3, (3, false, false), (3, false, false)),
        Err(Skip::NoThread)
    );
    assert_eq!(
        join_choice(3, (0, false, false), (0, false, false)),
        Err(Skip::NoThread)
    );
    // Hung threads.
    assert_eq!(
        join_choice(3, (7, true, false), (9, false, false)),
        Err(Skip::FrontHung)
    );
    assert_eq!(
        join_choice(3, (7, false, false), (9, true, false)),
        Err(Skip::TargetHung)
    );
}

#[test]
fn a_window_of_our_own_process_in_front_is_not_joined_from_another_thread() {
    let mut os = Fake::new();
    os.own_front = true;
    os.attach_works = true;
    os.attached_takes = true;
    let done = run(&mut os, &req());
    assert_eq!(done.way, Way::AttachedTarget);
    assert!(os.calls.contains(&format!("attach {TARGET_THREAD}")));
    assert!(!os.calls.contains(&format!("attach {FRONT_THREAD}")));
}

#[test]
fn a_front_window_that_does_not_answer_is_not_joined_by_an_activation_thread() {
    let mut os = Fake::new();
    os.front_silent = true;
    os.attach_works = true;
    os.attached_takes = true;
    os.inject_takes = true;
    let done = run(&mut os, &req());
    assert_eq!(done.steps[1], Step::NoJoin(Skip::FrontSilent));
    assert_eq!(os.attach_calls, 0, "never joined: {:?}", os.calls);
    assert_eq!(done.way, Way::Injected, "the keys go instead");
    assert_eq!(
        os.calls,
        ["set_foreground", "probe", "inject", "set_foreground"]
    );
}

#[test]
fn the_ui_thread_never_attaches_to_the_front_thread_and_goes_straight_to_the_keys() {
    // Without an attach the deactivation is posted to the game, not sent: the front thread is not joined, answering or
    // not, and nothing is probed (the probe would only delay the keys).
    for front_silent in [false, true] {
        let mut os = Fake::new();
        os.front_silent = front_silent;
        os.attach_works = true;
        os.attached_takes = true;
        os.inject_takes = true;
        let mut r = req();
        r.waits = 0;
        let done = run(&mut os, &r);
        assert_eq!(
            done.steps[1],
            Step::NoJoin(Skip::UiThread),
            "{front_silent}"
        );
        assert_eq!(os.attach_calls, 0, "never joined: {:?}", os.calls);
        assert_eq!(done.way, Way::Injected);
        assert_eq!(os.calls, ["set_foreground", "inject", "set_foreground"]);
    }
}

#[test]
fn the_front_window_is_probed_only_before_a_front_join_on_an_activation_thread() {
    // A front window that answers is probed, then joined.
    let mut os = Fake::new();
    os.attach_works = true;
    os.attached_takes = true;
    assert_eq!(run(&mut os, &req()).way, Way::Attached);
    assert_eq!(os.calls[1], "probe", "before the attach: {:?}", os.calls);
    // No other program in front: the target's thread is joined, nothing is probed, on either kind of thread.
    for waits in [0, WAIT_TICKS] {
        let mut os = Fake::new();
        os.front_thread = 0;
        os.front_silent = true;
        os.attach_works = true;
        os.attached_takes = true;
        let mut r = req();
        r.waits = waits;
        assert_eq!(run(&mut os, &r).way, Way::AttachedTarget, "{waits}");
        assert!(!os.calls.contains(&"probe".to_string()), "{waits}");
    }
}

#[test]
fn one_more_plain_call_follows_the_first_pause_after_the_keys() {
    // The system handled the keys a moment after `SendInput` returned: the second call takes, after one pause only.
    let mut os = Fake::new();
    os.inject_takes_second = true;
    let done = run(&mut os, &req());
    assert_eq!(done.way, Way::Injected);
    assert_eq!(os.pauses, 1);
    assert_eq!(
        os.calls[os.calls.len() - 3..],
        ["inject", "set_foreground", "set_foreground"]
    );
    // On the UI thread nothing pauses, so no second call: the single check stands.
    let mut os = Fake::new();
    os.inject_takes_second = true;
    let mut r = req();
    r.waits = 0;
    assert_eq!(run(&mut os, &r).way, Way::Raised);
    assert_eq!(os.pauses, 0);
    assert_eq!(
        os.calls.iter().filter(|c| *c == "set_foreground").count(),
        2,
        "the plain call and the one after the keys: {:?}",
        os.calls
    );
}

#[test]
fn a_refused_detach_is_tried_once_more() {
    for (fails, calls, failed) in [(0, 1, false), (1, 2, false), (2, 2, true)] {
        let mut os = Fake::new();
        os.attach_works = true;
        os.attached_takes = true;
        os.detach_fails = fails;
        let done = run(&mut os, &req());
        assert_eq!(os.detach_calls, calls, "{fails} refusals");
        assert_eq!(
            done.steps[1],
            Step::Join {
                join: Join::Front,
                thread: FRONT_THREAD,
                outcome: Joined::Taken,
                detach_failed: failed,
            },
            "{fails} refusals"
        );
    }
}

#[test]
fn a_held_shift_ctrl_or_win_stops_the_keys_and_the_reason_is_logged() {
    for held in [
        Held {
            shift: true,
            ..Held::default()
        },
        Held {
            ctrl: true,
            ..Held::default()
        },
        Held {
            win: true,
            alt: true,
            ..Held::default()
        },
    ] {
        let mut os = Fake::new();
        os.held = held;
        os.inject_takes = true;
        let done = run(&mut os, &req());
        assert!(
            !os.calls.iter().any(|c| c.starts_with("inject")),
            "{held:?}"
        );
        assert!(done.steps.contains(&Step::KeysHeld(held)), "{held:?}");
        assert_eq!(done.way, Way::Raised, "straight on to the last resort");
    }
    assert_eq!(
        Step::KeysHeld(Held {
            shift: true,
            alt: true,
            ..Held::default()
        })
        .to_string(),
        "no keys: Shift+Alt held"
    );
}

#[test]
fn with_alt_already_held_only_the_key_tap_is_sent() {
    let mut os = Fake::new();
    os.held = Held {
        alt: true,
        ..Held::default()
    };
    os.inject_takes = true;
    let done = run(&mut os, &req());
    assert_eq!(done.way, Way::Injected);
    assert!(os.calls.contains(&"inject alt_held".to_string()));
    assert_eq!(
        done.steps.last(),
        Some(&Step::Inject {
            alt_held: true,
            sent: true,
            taken: true
        })
    );
    // Nothing held: the whole sequence.
    let mut os = Fake::new();
    os.inject_takes = true;
    run(&mut os, &req());
    assert!(os.calls.contains(&"inject".to_string()));
}

#[test]
fn the_report_names_every_step_in_order() {
    let r = Report {
        way: Way::Injected,
        before: "0x10 pid 4 (other)".into(),
        after: "0x30 pid 8 (other)".into(),
        steps: vec![
            Step::Restore {
                queued: true,
                activate: true,
            },
            Step::Plain { error: Some(0) },
            Step::Join {
                join: Join::Front,
                thread: 7,
                outcome: Joined::Refused(5),
                detach_failed: true,
            },
            Step::Inject {
                alt_held: false,
                sent: true,
                taken: true,
            },
        ],
    };
    assert_eq!(
        r.describe(),
        "front before 0x10 pid 4 (other); restore queued; plain refused (error 0); \
         attach front thread 7: refused (error 5) (detach failed); inject Alt tap: sent, plain taken; \
         front after 0x30 pid 8 (other)"
    );
    let skipped = [
        (
            Step::Restore {
                queued: false,
                activate: false,
            },
            "restore without activation refused",
        ),
        (
            Step::NoJoin(Skip::FrontSilent),
            "no attach: front window does not answer",
        ),
        (
            Step::Inject {
                alt_held: true,
                sent: false,
                taken: false,
            },
            "inject key tap: not sent, plain refused",
        ),
        (
            Step::NoJoin(Skip::FrontHung),
            "no attach: front thread hung",
        ),
        (Step::NoJoin(Skip::NoThread), "no attach: no thread to join"),
        (
            Step::NotEntitled,
            "other input since: nothing beyond the plain call",
        ),
        (
            Step::Raise { queued: false },
            "z-order raise without activation: refused",
        ),
        (
            joined(Join::Target, 9, Joined::NotAttached),
            "attach target thread 9: not attached",
        ),
    ];
    for (step, text) in skipped {
        assert_eq!(step.to_string(), text);
    }
}
