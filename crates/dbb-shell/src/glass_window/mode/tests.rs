use super::*;
use Action::*;

fn on() -> Inputs {
    Inputs {
        setting: true,
        has_glass: true,
        env_ok: true,
        fullscreen: false,
        ready: true,
    }
}

/// A machine that has started and got its first frame.
fn live(t0: Instant) -> Machine {
    let mut m = Machine::default();
    m.set_inputs(on(), t0);
    m.first_frame();
    assert!(m.is_live());
    m
}

#[test]
fn option_b_is_the_start_and_with_the_setting_off_nothing_ever_starts() {
    let t0 = Instant::now();
    let mut m = Machine::default();
    assert_eq!(m.phase(), Phase::Dwm);
    assert!(!m.has_source());
    // Everything else on, the setting off: no source.
    for fullscreen in [false, true] {
        let inputs = Inputs {
            setting: false,
            fullscreen,
            ..on()
        };
        assert_eq!(m.set_inputs(inputs, t0), vec![]);
    }
    assert_eq!(
        m.first_frame(),
        vec![],
        "a frame nobody asked for hands nothing over"
    );
    assert_eq!(m.deadline(), None);
}

#[test]
fn switching_on_starts_the_source_and_the_first_frame_hands_over() {
    let t0 = Instant::now();
    let mut m = Machine::default();
    assert_eq!(m.set_inputs(on(), t0), vec![StartSource]);
    assert_eq!(
        m.phase(),
        Phase::Starting {
            deadline: t0 + FIRST_FRAME_DEADLINE
        }
    );
    assert!(
        m.has_source() && !m.is_live(),
        "option B keeps showing until the first frame"
    );
    assert_eq!(m.deadline(), Some(t0 + FIRST_FRAME_DEADLINE));
    assert_eq!(m.first_frame(), vec![HandOver]);
    assert!(m.is_live());
    assert_eq!(m.deadline(), None, "no wait once live");
    assert_eq!(m.first_frame(), vec![], "later frames are not hand-overs");
}

#[test]
fn the_same_inputs_again_change_nothing() {
    let t0 = Instant::now();
    let mut m = live(t0);
    assert_eq!(m.set_inputs(on(), t0), vec![]);
    assert!(m.is_live());
}

#[test]
fn switching_off_stops_the_source_from_every_phase() {
    let t0 = Instant::now();
    let off = Inputs {
        setting: false,
        ..on()
    };

    let mut starting = Machine::default();
    starting.set_inputs(on(), t0);
    assert_eq!(starting.set_inputs(off, t0), vec![StopSource]);
    assert_eq!(
        (starting.phase(), starting.has_source()),
        (Phase::Dwm, false)
    );

    let mut m = live(t0);
    assert_eq!(
        m.set_inputs(off, t0),
        vec![ShowDwm, StopSource],
        "B first, then the source goes"
    );
    assert_eq!(m.phase(), Phase::Dwm);

    let mut paused = live(t0);
    paused.set_inputs(
        Inputs {
            fullscreen: true,
            ..on()
        },
        t0,
    );
    assert_eq!(paused.phase(), Phase::Paused);
    assert_eq!(
        paused.set_inputs(
            Inputs {
                fullscreen: true,
                ..off
            },
            t0
        ),
        vec![StopSource],
        "B already shows"
    );
    assert_eq!(paused.phase(), Phase::Dwm);
}

#[test]
fn a_fullscreen_app_pauses_refraction_and_its_end_resumes_it() {
    let t0 = Instant::now();
    let mut m = live(t0);
    let fs = Inputs {
        fullscreen: true,
        ..on()
    };
    assert_eq!(m.set_inputs(fs, t0), vec![ShowDwm, SuspendSource]);
    assert_eq!(m.phase(), Phase::Paused);
    assert!(m.has_source(), "suspended, not destroyed");
    assert_eq!(m.deadline(), None, "a paused source owes no frame");

    let t1 = t0 + Duration::from_secs(60);
    assert_eq!(m.set_inputs(on(), t1), vec![ResumeSource]);
    assert_eq!(
        m.phase(),
        Phase::Starting {
            deadline: t1 + FIRST_FRAME_DEADLINE
        }
    );
    assert_eq!(m.first_frame(), vec![HandOver]);
    assert!(m.is_live());
}

#[test]
fn a_fullscreen_app_during_the_start_pauses_it_without_touching_what_shows() {
    let t0 = Instant::now();
    let mut m = Machine::default();
    m.set_inputs(on(), t0);
    assert_eq!(
        m.set_inputs(
            Inputs {
                fullscreen: true,
                ..on()
            },
            t0
        ),
        vec![SuspendSource]
    );
    assert_eq!(m.phase(), Phase::Paused);
}

#[test]
fn setting_on_under_a_fullscreen_app_waits_for_it_to_leave() {
    let t0 = Instant::now();
    let mut m = Machine::default();
    assert_eq!(
        m.set_inputs(
            Inputs {
                fullscreen: true,
                ..on()
            },
            t0
        ),
        vec![],
        "no source under a fullscreen app"
    );
    assert!(!m.has_source());
    assert_eq!(m.set_inputs(on(), t0), vec![StartSource]);
}

#[test]
fn transparency_off_high_contrast_and_energy_saver_send_refraction_back_to_b() {
    // They all arrive as `env_ok = false`.
    let t0 = Instant::now();
    let mut m = live(t0);
    let bad = Inputs {
        env_ok: false,
        ..on()
    };
    assert_eq!(m.set_inputs(bad, t0), vec![ShowDwm, StopSource]);
    assert_eq!(m.phase(), Phase::Dwm);
    assert_eq!(
        m.failure(),
        None,
        "an environment is not a failure: it starts again by itself"
    );
    assert_eq!(m.set_inputs(on(), t0), vec![StartSource]);
    // And while it is not ok, a setting that is on does not start anything.
    let mut n = Machine::default();
    assert_eq!(n.set_inputs(bad, t0), vec![]);
    assert!(!n.has_source());
}

#[test]
fn no_glass_or_no_gpu_means_no_source() {
    let t0 = Instant::now();
    for inputs in [
        Inputs {
            has_glass: false,
            ..on()
        },
        Inputs {
            ready: false,
            ..on()
        },
    ] {
        let mut m = Machine::default();
        assert_eq!(m.set_inputs(inputs, t0), vec![]);
        assert!(!m.has_source());
    }
    // A device that is lost while refraction shows: B, source gone; back by itself once the GPU is rebuilt.
    let mut m = live(t0);
    assert_eq!(
        m.set_inputs(
            Inputs {
                ready: false,
                ..on()
            },
            t0
        ),
        vec![ShowDwm, StopSource]
    );
    assert_eq!(m.set_inputs(on(), t0), vec![StartSource]);
}

#[test]
fn no_first_frame_in_two_seconds_is_a_failure_that_waits_for_a_retry() {
    let t0 = Instant::now();
    let mut m = Machine::default();
    m.set_inputs(on(), t0);
    assert_eq!(m.tick(t0 + Duration::from_millis(1999)), vec![]);
    assert_eq!(
        m.tick(t0 + FIRST_FRAME_DEADLINE),
        vec![StopSource],
        "B already shows: only the source goes"
    );
    assert_eq!(
        (m.phase(), m.failure()),
        (Phase::Dwm, Some(Failure::NoFirstFrame))
    );
    // Latched: the same inputs, again and again, do not restart it.
    for _ in 0..3 {
        assert_eq!(m.set_inputs(on(), t0 + Duration::from_secs(5)), vec![]);
    }
    // A retry trigger starts it again, with a new deadline.
    let t1 = t0 + Duration::from_secs(30);
    assert_eq!(m.retry(t1), vec![StartSource]);
    assert_eq!(m.deadline(), Some(t1 + FIRST_FRAME_DEADLINE));
    assert_eq!(m.failure(), None);
}

#[test]
fn a_slow_worker_start_is_not_a_missing_first_frame() {
    let t0 = Instant::now();
    let mut m = Machine::default();
    m.set_inputs(on(), t0);
    m.worker_started(t0);
    // Three seconds of worker (a slow logon): no failure.
    let slow = t0 + Duration::from_secs(3);
    assert_eq!(m.tick(slow), vec![]);
    assert_eq!(m.deadline(), Some(t0 + WORKER_DEADLINE));
    // The worker ends: the two seconds start now.
    m.worker_done(slow);
    assert_eq!(m.deadline(), Some(slow + FIRST_FRAME_DEADLINE));
    assert_eq!(m.tick(slow + Duration::from_millis(1999)), vec![]);
    assert_eq!(m.tick(slow + FIRST_FRAME_DEADLINE), vec![StopSource]);
    assert_eq!(m.failure(), Some(Failure::NoFirstFrame));
}

#[test]
fn a_worker_that_never_ends_fails_after_the_worker_limit() {
    let t0 = Instant::now();
    let mut m = Machine::default();
    m.set_inputs(on(), t0);
    m.worker_started(t0);
    assert_eq!(
        m.tick(t0 + WORKER_DEADLINE - Duration::from_millis(1)),
        vec![]
    );
    assert_eq!(m.tick(t0 + WORKER_DEADLINE), vec![StopSource]);
    assert_eq!(m.failure(), Some(Failure::NoFirstFrame));
}

#[test]
fn the_worker_calls_change_nothing_outside_a_start() {
    let t0 = Instant::now();
    let mut m = live(t0);
    m.worker_started(t0);
    m.worker_done(t0);
    assert!(m.is_live());
    assert_eq!(m.deadline(), None);
    let mut d = Machine::default();
    d.worker_started(t0);
    d.worker_done(t0);
    assert_eq!(d.phase(), Phase::Dwm);
}

#[test]
fn a_restart_stops_the_source_without_a_failure_and_starts_it_again_at_once() {
    let t0 = Instant::now();
    let mut m = live(t0);
    assert_eq!(m.restart(t0), vec![ShowDwm, StopSource, StartSource]);
    assert_eq!(m.failure(), None, "another monitor is not a failure");
    assert_eq!(
        m.phase(),
        Phase::Starting {
            deadline: t0 + FIRST_FRAME_DEADLINE
        }
    );

    // From a start, a pause and no source at all.
    assert_eq!(m.restart(t0), vec![StopSource, StartSource]);
    let mut paused = live(t0);
    paused.set_inputs(
        Inputs {
            fullscreen: true,
            ..on()
        },
        t0,
    );
    assert_eq!(
        paused.restart(t0),
        vec![StopSource],
        "paused: nothing starts under a fullscreen app"
    );
    assert_eq!(paused.phase(), Phase::Dwm);
    assert_eq!(
        paused.set_inputs(on(), t0),
        vec![StartSource],
        "and its end starts it for the new monitor"
    );
    assert_eq!(Machine::default().restart(t0), vec![]);

    // A failure that was latched stays latched.
    let mut failed = live(t0);
    failed.fail(Failure::SourceError);
    assert_eq!(failed.restart(t0), vec![]);
    assert_eq!(failed.failure(), Some(Failure::SourceError));
}

#[test]
fn a_frame_in_time_cancels_the_deadline() {
    let t0 = Instant::now();
    let mut m = Machine::default();
    m.set_inputs(on(), t0);
    m.first_frame();
    assert_eq!(
        m.tick(t0 + Duration::from_secs(60)),
        vec![],
        "a live window owes no frames"
    );
    assert!(m.is_live());
}

#[test]
fn a_capture_that_closes_while_live_shows_b_and_waits_for_a_retry() {
    let t0 = Instant::now();
    let mut m = live(t0);
    assert_eq!(m.fail(Failure::CaptureClosed), vec![ShowDwm, StopSource]);
    assert_eq!(
        (m.phase(), m.failure()),
        (Phase::Dwm, Some(Failure::CaptureClosed))
    );
    assert_eq!(m.set_inputs(on(), t0), vec![], "latched");
    // Unlock, display change, a system change: one trigger.
    assert_eq!(m.retry(t0 + Duration::from_secs(9)), vec![StartSource]);
}

#[test]
fn a_failure_while_starting_or_paused_only_stops_the_source() {
    let t0 = Instant::now();
    let mut m = Machine::default();
    m.set_inputs(on(), t0);
    assert_eq!(m.fail(Failure::SourceError), vec![StopSource]);

    let mut p = live(t0);
    p.set_inputs(
        Inputs {
            fullscreen: true,
            ..on()
        },
        t0,
    );
    assert_eq!(p.fail(Failure::SourceError), vec![StopSource]);
    assert!(!p.has_source());
}

#[test]
fn a_failure_with_no_source_is_ignored() {
    let mut m = Machine::default();
    assert_eq!(m.fail(Failure::CaptureClosed), vec![]);
    assert_eq!(
        m.failure(),
        None,
        "a stale report does not block a later start"
    );
}

#[test]
fn toggling_the_setting_is_a_retry_trigger() {
    let t0 = Instant::now();
    let mut m = Machine::default();
    m.set_inputs(on(), t0);
    m.fail(Failure::CaptureClosed);
    let off = Inputs {
        setting: false,
        ..on()
    };
    assert_eq!(m.set_inputs(off, t0), vec![]);
    assert_eq!(
        m.failure(),
        Some(Failure::CaptureClosed),
        "off alone forgets nothing"
    );
    assert_eq!(
        m.set_inputs(on(), t0),
        vec![StartSource],
        "the toggle back on is the retry"
    );
    assert_eq!(m.failure(), None);
}

#[test]
fn a_retry_with_nothing_wanted_or_already_running_does_nothing() {
    let t0 = Instant::now();
    let mut m = Machine::default();
    assert_eq!(m.retry(t0), vec![]);
    let mut live = live(t0);
    assert_eq!(live.retry(t0), vec![], "running sources are left alone");
    assert!(live.is_live());
}

#[test]
fn a_resized_region_hands_over_again_at_its_first_frame() {
    let t0 = Instant::now();
    let mut m = live(t0);
    let t1 = t0 + Duration::from_secs(3);
    assert_eq!(m.region_resized(t1), vec![ShowDwm]);
    assert_eq!(
        m.phase(),
        Phase::Starting {
            deadline: t1 + FIRST_FRAME_DEADLINE
        }
    );
    assert_eq!(m.first_frame(), vec![HandOver]);
    // Not live: nothing to take back.
    let mut d = Machine::default();
    assert_eq!(d.region_resized(t1), vec![]);
}

// Popups (menus, popovers): a window that is not shown is "paused" (`refraction::paused`), so it arrives here as
// `fullscreen: true`.

/// A popup window that is not on the screen.
fn off_screen() -> Inputs {
    Inputs {
        fullscreen: true,
        ..on()
    }
}

#[test]
fn a_popup_makes_no_source_until_it_is_shown_then_shows_b_until_its_first_frame() {
    let t0 = Instant::now();
    let mut m = Machine::default();
    // Made and drawn once (its overlay), not shown: nothing starts.
    assert_eq!(m.set_inputs(off_screen(), t0), vec![]);
    assert!(!m.has_source());
    // `show_popup`: the source starts, option B is what shows.
    assert_eq!(m.set_inputs(on(), t0), vec![StartSource]);
    assert!(
        m.has_source() && !m.is_live(),
        "the popup is on screen in option B"
    );
    assert_eq!(m.deadline(), Some(t0 + FIRST_FRAME_DEADLINE));
    // The first frame swaps to refraction.
    assert_eq!(m.first_frame(), vec![HandOver]);
    assert!(m.is_live());
}

#[test]
fn a_popup_closed_before_its_first_frame_leaves_nothing_waiting() {
    let t0 = Instant::now();
    let mut m = Machine::default();
    m.set_inputs(on(), t0);
    // A submenu level hidden again before its frame came: suspended with no deadline (no timer stays armed).
    assert_eq!(m.set_inputs(off_screen(), t0), vec![SuspendSource]);
    assert_eq!(m.deadline(), None);
    assert_eq!(
        m.tick(t0 + Duration::from_secs(60)),
        vec![],
        "a hidden popup owes no frame and never fails for one"
    );
    assert_eq!(m.failure(), None);
    // Shown again: the session resumes and the first-frame wait starts over.
    let t1 = t0 + Duration::from_secs(61);
    assert_eq!(m.set_inputs(on(), t1), vec![ResumeSource]);
    assert_eq!(m.deadline(), Some(t1 + FIRST_FRAME_DEADLINE));
    // The popup itself closing is the window's drop, which stops the source whatever the phase; the machine's part is
    // that `StopSource` is the only way out of Starting, so a source is never left without an owner.
    assert_eq!(
        m.set_inputs(
            Inputs {
                setting: false,
                ..off_screen()
            },
            t1
        ),
        vec![StopSource]
    );
    assert!(!m.has_source());
}

#[test]
fn a_pinned_popup_hidden_by_a_fullscreen_app_pauses_and_its_return_resumes() {
    let t0 = Instant::now();
    let mut m = live(t0);
    assert_eq!(
        m.set_inputs(off_screen(), t0),
        vec![ShowDwm, SuspendSource],
        "hidden: B for the frame in between, source paused"
    );
    assert!(m.has_source() && m.deadline().is_none());
    let t1 = t0 + Duration::from_secs(30);
    assert_eq!(m.set_inputs(on(), t1), vec![ResumeSource]);
    assert_eq!(m.first_frame(), vec![HandOver]);
    assert!(m.is_live());
}

#[test]
fn switching_twenty_times_leaves_no_source_behind() {
    // Every start has exactly one stop: the count of sources alive never goes above one or stays after the last off.
    let t0 = Instant::now();
    let mut m = Machine::default();
    let mut alive = 0i32;
    let mut run = |actions: Vec<Action>| {
        for a in actions {
            match a {
                StartSource => alive += 1,
                StopSource => alive -= 1,
                _ => {}
            }
            assert!((0..=1).contains(&alive), "{alive} sources after {a:?}");
        }
    };
    for i in 0..20 {
        run(m.set_inputs(on(), t0));
        if i % 3 == 0 {
            run(m.first_frame());
        }
        if i % 4 == 0 {
            run(m.set_inputs(
                Inputs {
                    fullscreen: true,
                    ..on()
                },
                t0,
            ));
        }
        if i % 5 == 0 {
            run(m.fail(Failure::SourceError));
            run(m.retry(t0));
        }
        run(m.set_inputs(
            Inputs {
                setting: false,
                ..on()
            },
            t0,
        ));
        assert!(!m.has_source(), "after the switch {i} off");
    }
    assert_eq!(alive, 0);
}
