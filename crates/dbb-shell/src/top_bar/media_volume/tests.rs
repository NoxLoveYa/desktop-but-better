use super::*;

fn track() -> Rect {
    Rect {
        left: 100,
        top: 16,
        right: 164,
        bottom: 20,
    }
}

#[test]
fn the_pointer_maps_linearly_onto_the_track_and_the_ends_clamp() {
    let t = track();
    assert_eq!(volume_at(100, t), 0.0);
    assert_eq!(volume_at(164, t), 1.0);
    assert_eq!(volume_at(132, t), 0.5);
    // Whole percent: 1 px of 64 is 1.5625 %, rounded.
    assert_eq!(volume_at(101, t), 0.02);
    // Beyond either end, and far outside the bar (a drag with the pointer captured).
    assert_eq!(volume_at(60, t), 0.0);
    assert_eq!(volume_at(-300, t), 0.0);
    assert_eq!(volume_at(900, t), 1.0);
}

#[test]
fn an_empty_track_is_zero() {
    let t = Rect {
        right: 100,
        ..track()
    };
    assert_eq!(volume_at(150, t), 0.0);
}

#[test]
fn the_knob_runs_from_the_left_edge_to_the_right_edge() {
    let t = track();
    assert_eq!(knob_x(t, 0), 100.0);
    assert_eq!(knob_x(t, 50), 132.0);
    assert_eq!(knob_x(t, 100), 164.0);
    assert_eq!(knob_x(t, 250), 164.0, "past 100 % stays on the track");
    // The knob under a pointer is where the pointer is (to the pixel, within the rounding of whole percent).
    for x in 100..=164 {
        let at = knob_x(t, percent_of(volume_at(x, t)));
        assert!(
            (at - x as f32).abs() <= 0.5 * 64.0 / 100.0 + 1e-3,
            "x {x}: {at}"
        );
    }
}

#[test]
fn the_wheel_steps_by_5_percent_and_stays_within_0_and_100() {
    assert_eq!(stepped(50, 1), 55);
    assert_eq!(stepped(50, -1), 45);
    assert_eq!(stepped(50, 3), 65);
    assert_eq!(stepped(98, 1), 100);
    assert_eq!(stepped(100, 5), 100);
    assert_eq!(stepped(3, -1), 0);
    assert_eq!(stepped(0, -4), 0);
    assert_eq!(stepped(0, 0), 0);
}

#[test]
fn percent_is_rounded_and_clamped() {
    assert_eq!(percent_of(0.0), 0);
    assert_eq!(percent_of(0.426), 43);
    assert_eq!(percent_of(1.0), 100);
    assert_eq!(percent_of(1.7), 100);
    assert_eq!(percent_of(-0.2), 0);
}

fn level(volume: f32, muted: bool, scope: Scope) -> Level {
    Level {
        volume,
        muted,
        scope,
    }
}

#[test]
fn only_the_apps_own_session_has_a_slider() {
    assert_eq!(draw_of(None), None);
    assert_eq!(
        draw_of(Some(level(0.43, false, Scope::App))),
        Some(Draw {
            percent: 43,
            muted: false
        })
    );
    assert_eq!(
        draw_of(Some(level(0.0, true, Scope::App))),
        Some(Draw {
            percent: 0,
            muted: true
        })
    );
    // No audio session (an Arc tab, an app that is not playing): the popover shows the system volume, the bar nothing.
    assert_eq!(draw_of(Some(level(0.43, false, Scope::System))), None);
}
