use super::*;

#[test]
fn the_glyph_follows_the_level_in_thirds() {
    assert_eq!(glyph_for(0, false), Glyph::Speaker0);
    assert_eq!(
        (glyph_for(1, false), glyph_for(33, false)),
        (Glyph::Speaker1, Glyph::Speaker1)
    );
    assert_eq!(
        (glyph_for(34, false), glyph_for(66, false)),
        (Glyph::Speaker2, Glyph::Speaker2)
    );
    assert_eq!(
        (glyph_for(67, false), glyph_for(100, false)),
        (Glyph::Speaker3, Glyph::Speaker3)
    );
}

#[test]
fn muted_wins_at_every_level() {
    for p in [0, 1, 50, 100] {
        assert_eq!(glyph_for(p, true), Glyph::SpeakerMuted, "{p}");
    }
}

#[test]
fn a_notch_is_one_step_and_a_precision_wheel_adds_up() {
    let mut w = Wheel::default();
    assert_eq!(w.push(120), 1);
    assert_eq!(w.push(-120), -1);
    assert_eq!(w.push(240), 2, "a fast wheel sends several notches at once");
    // A precision wheel: 30 four times make one notch.
    assert_eq!(
        [w.push(30), w.push(30), w.push(30), w.push(30)],
        [0, 0, 0, 1]
    );
    assert_eq!(w.push(0), 0);
}

#[test]
fn a_turn_the_other_way_forgets_the_leftover() {
    let mut w = Wheel::default();
    assert_eq!(w.push(90), 0);
    // 90 forward then 60 back is not "30 forward": it starts again from the new direction.
    assert_eq!(w.push(-60), 0);
    assert_eq!(w.push(-60), -1);
    let mut w = Wheel::default();
    w.push(100);
    w.reset();
    assert_eq!(w.push(100), 0, "the 100 before the reset is gone");
    assert_eq!(w.push(20), 1);
}

#[test]
fn a_leftover_over_a_notch_keeps_the_remainder() {
    let mut w = Wheel::default();
    assert_eq!(w.push(150), 1);
    assert_eq!(w.push(90), 1, "30 left over plus 90 completes the second");
    assert_eq!(
        w.push(-i32::MAX),
        -17_895_697,
        "no overflow on a silly delta"
    );
}

#[test]
fn a_step_is_two_percent_and_stays_in_range() {
    assert_eq!(
        (stepped(50, 1), stepped(50, -1), stepped(50, 3)),
        (52, 48, 56)
    );
    assert_eq!(
        (
            stepped(99, 1),
            stepped(1, -1),
            stepped(0, -5),
            stepped(100, 5)
        ),
        (100, 0, 0, 100)
    );
    assert_eq!(stepped(40, 0), 40);
}
