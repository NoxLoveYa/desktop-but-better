//! The move bits of the trigger's user data: a move is posted only while the dock is up, one in flight at a time, and a
//! failed post is not counted as in flight.

use super::*;

/// What `after_move` does for `flags`: the new flags and whether it tried to post.
fn moved(flags: isize, posted: bool) -> (isize, bool) {
    let mut tried = false;
    let next = after_move(flags, || {
        tried = true;
        posted
    });
    (next, tried)
}

#[test]
fn a_move_is_posted_only_with_moves_set() {
    for flags in [0, TRACKING, TRACKING | DWELL] {
        assert_eq!(moved(flags, true), (flags, false), "flags {flags}");
    }
    let on = TRACKING | MOVES;
    assert_eq!(moved(on, true), (on | MOVE_PENDING, true));
}

#[test]
fn at_most_one_move_is_in_flight_and_taking_it_re_arms() {
    let on = TRACKING | MOVES;
    let (flying, _) = moved(on, true);
    assert_eq!(
        moved(flying, true),
        (flying, false),
        "none while one is in flight"
    );
    let taken = after_take(flying);
    assert_eq!(taken, on, "only the bit goes");
    assert_eq!(moved(taken, true), (flying, true), "the next one posts");
    // Taking when none is in flight changes nothing.
    assert_eq!(after_take(on), on);
}

#[test]
fn a_move_that_could_not_be_posted_is_not_in_flight() {
    let on = TRACKING | MOVES;
    assert_eq!(moved(on, false), (on, true), "tried, not set");
    assert_eq!(
        moved(on, true),
        (on | MOVE_PENDING, true),
        "the next move tries again"
    );
}
