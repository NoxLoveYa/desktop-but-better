use super::*;

const FREE: Facts = Facts {
    fullscreen: false,
    locked: false,
    popup_open: false,
};

fn dwell() -> CornerEvent {
    CornerEvent::Dwell { buttons: false }
}

/// Feeds `events` to a fresh visit; the steps they gave.
fn run(events: &[CornerEvent], facts: &Facts) -> Vec<Step> {
    let mut v = Visit::default();
    events.iter().map(|e| on_event(&mut v, *e, facts)).collect()
}

#[test]
fn a_dwell_after_the_enter_fires_once_per_visit() {
    let mut v = Visit::default();
    assert_eq!(on_event(&mut v, CornerEvent::Enter, &FREE), Step::Nothing);
    assert_eq!(on_event(&mut v, dwell(), &FREE), Step::Fire);
    // A second dwell of the same visit (a new hover request) does not fire again.
    assert_eq!(on_event(&mut v, dwell(), &FREE), Step::Nothing);
}

#[test]
fn leaving_rearms_the_corner() {
    let mut v = Visit::default();
    on_event(&mut v, CornerEvent::Enter, &FREE);
    assert_eq!(on_event(&mut v, dwell(), &FREE), Step::Fire);
    assert_eq!(on_event(&mut v, CornerEvent::Leave, &FREE), Step::Nothing);
    on_event(&mut v, CornerEvent::Enter, &FREE);
    assert_eq!(on_event(&mut v, dwell(), &FREE), Step::Fire);
}

#[test]
fn a_dwell_with_no_enter_does_not_fire() {
    assert_eq!(run(&[dwell()], &FREE), [Step::Nothing]);
}

#[test]
fn a_held_button_blocks_the_dwell() {
    let held = CornerEvent::Dwell { buttons: true };
    assert_eq!(
        run(&[CornerEvent::Enter, held], &FREE),
        [Step::Nothing, Step::Nothing]
    );
}

#[test]
fn a_press_disarms_the_rest_of_the_visit() {
    assert_eq!(
        run(&[CornerEvent::Enter, CornerEvent::Button, dwell()], &FREE),
        [Step::Nothing; 3]
    );
    // The next visit is clean.
    let mut v = Visit::default();
    on_event(&mut v, CornerEvent::Enter, &FREE);
    on_event(&mut v, CornerEvent::Button, &FREE);
    on_event(&mut v, CornerEvent::Leave, &FREE);
    on_event(&mut v, CornerEvent::Enter, &FREE);
    assert_eq!(on_event(&mut v, dwell(), &FREE), Step::Fire);
}

#[test]
fn fullscreen_locked_and_a_popup_each_block_the_dwell() {
    for facts in [
        Facts {
            fullscreen: true,
            ..FREE
        },
        Facts {
            locked: true,
            ..FREE
        },
        Facts {
            popup_open: true,
            ..FREE
        },
    ] {
        assert_eq!(
            run(&[CornerEvent::Enter, dwell()], &facts),
            [Step::Nothing, Step::Nothing],
            "{facts:?}"
        );
    }
}

#[test]
fn a_blocked_dwell_leaves_the_visit_armed() {
    // Blocked, then free: a later dwell of the same visit (a popup closed meanwhile) may still fire.
    let mut v = Visit::default();
    on_event(&mut v, CornerEvent::Enter, &FREE);
    let busy = Facts {
        locked: true,
        ..FREE
    };
    assert_eq!(on_event(&mut v, dwell(), &busy), Step::Nothing);
    assert_eq!(on_event(&mut v, dwell(), &FREE), Step::Fire);
}

#[test]
fn a_delay_of_zero_posts_the_enter_and_the_dwell_together() {
    assert_eq!(
        run(&[CornerEvent::Enter, dwell()], &FREE),
        [Step::Nothing, Step::Fire]
    );
}

#[test]
fn the_wire_format_round_trips() {
    for p in [
        Posted {
            kind: Kind::Enter,
            keys: 0,
            msg: 0,
        },
        Posted {
            kind: Kind::Dwell,
            keys: 0x13,
            msg: 0,
        },
        Posted {
            kind: Kind::Leave,
            keys: 0,
            msg: 0,
        },
        Posted {
            kind: Kind::Button,
            keys: 0x0001,
            msg: 0x0201,
        },
        Posted {
            kind: Kind::Button,
            keys: u16::MAX,
            msg: u32::MAX,
        },
    ] {
        assert_eq!(Posted::unpack(p.pack()), p);
    }
}

#[test]
fn an_unknown_kind_reads_as_a_leave() {
    assert_eq!(Posted::unpack(0x7F).kind, Kind::Leave);
}

#[test]
fn only_the_button_flags_count_as_a_held_button() {
    let dwell_with = |keys| {
        Posted {
            kind: Kind::Dwell,
            keys,
            msg: 0,
        }
        .event()
    };
    // MK_SHIFT and MK_CONTROL are modifiers.
    assert_eq!(dwell_with(0x4 | 0x8), CornerEvent::Dwell { buttons: false });
    for mk in [0x1, 0x2, 0x10, 0x20, 0x40] {
        assert_eq!(
            dwell_with(mk),
            CornerEvent::Dwell { buttons: true },
            "{mk:#x}"
        );
    }
}
