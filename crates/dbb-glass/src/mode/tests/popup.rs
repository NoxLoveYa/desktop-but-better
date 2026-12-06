//! Popups (menus, popovers): a window that is not shown is paused.

use super::*;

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
