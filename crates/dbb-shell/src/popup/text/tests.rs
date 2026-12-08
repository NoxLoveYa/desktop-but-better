use super::*;
use crate::popup::{wants_text, window::Gone, Content};

const HIGH_GRIN: u16 = 0xD83D;
const LOW_GRIN: u16 = 0xDE00;

fn rect(left: i32, top: i32, w: i32, h: i32) -> Rect {
    Rect {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

#[test]
fn a_surrogate_pair_is_one_character_once_both_halves_are_in() {
    let (pending, first) = pair(None, HIGH_GRIN);
    assert_eq!((pending, first), (Some(HIGH_GRIN), None));
    assert_eq!(pair(pending, LOW_GRIN), (None, Some('😀')));
    // Another pair, a letter in the astral planes of mathematics.
    let (pending, _) = pair(None, 0xD835);
    assert_eq!(pair(pending, 0xDC00).1, Some('\u{1D400}'));
}

#[test]
fn a_lone_surrogate_is_dropped_and_never_pairs_with_the_wrong_thing() {
    // A low half with no high half before it.
    assert_eq!(pair(None, LOW_GRIN), (None, None));
    // A high half followed by a plain letter: the half goes, the letter stays.
    assert_eq!(pair(Some(HIGH_GRIN), u16::from(b'a')), (None, Some('a')));
    // A high half followed by another high half: the newer one waits.
    assert_eq!(pair(Some(HIGH_GRIN), 0xD83E), (Some(0xD83E), None));
    // Two low halves: the second has nothing to pair with.
    let (pending, c) = pair(Some(HIGH_GRIN), LOW_GRIN);
    assert_eq!((pending, c), (None, Some('😀')));
    assert_eq!(pair(pending, LOW_GRIN), (None, None));
}

#[test]
fn plain_characters_pass_and_control_characters_do_not() {
    assert_eq!(pair(None, u16::from(b'x')), (None, Some('x')));
    assert_eq!(pair(None, 0x00E9), (None, Some('é')));
    assert_eq!(pair(None, 0x4E2D), (None, Some('中')));
    for control in [0x08, 0x09, 0x0D, 0x1B, 0x7F, 0x85] {
        assert_eq!(pair(None, control), (None, None), "{control:#x}");
    }
}

#[test]
fn the_typed_character_waits_for_its_low_half_and_forgets_a_half_pair() {
    forget_pending();
    assert_eq!(typed_char(usize::from(HIGH_GRIN)), None);
    assert_eq!(typed_char(usize::from(LOW_GRIN)), Some('😀'));
    // A half that was left over is gone after `forget_pending`.
    assert_eq!(typed_char(usize::from(HIGH_GRIN)), None);
    forget_pending();
    assert_eq!(typed_char(usize::from(LOW_GRIN)), None);
    // A value no UTF-16 unit can have is no character.
    assert_eq!(typed_char(0x1_0000), None);
    assert_eq!(typed_char(usize::from(b'q')), Some('q'));
}

#[test]
fn only_the_window_that_asked_is_looked_up_as_wanting_text() {
    assert!(!wants_text(0));
    assert!(!wants_text(10));
    set_wanting(10, true);
    assert!(wants_text(10));
    assert!(!wants_text(11), "another window");
    assert!(!wants_text(0));
    // A window that never asked says no: the one that did is left alone.
    set_wanting(11, false);
    assert!(wants_text(10));
    set_wanting(10, false);
    assert!(!wants_text(10));
}

#[test]
fn a_popup_that_ends_drops_the_half_pair_only_when_it_had_the_text() {
    forget_pending();
    set_wanting(10, true);
    assert_eq!(typed_char(usize::from(HIGH_GRIN)), None);
    // Another popup (window 11) ends: the half pair of window 10 stays, and so does its text.
    set_wanting(11, false);
    assert!(wants_text(10));
    assert_eq!(typed_char(usize::from(LOW_GRIN)), Some('😀'));
    // The one that had it ends: no text, and the half pair it left is gone.
    assert_eq!(typed_char(usize::from(HIGH_GRIN)), None);
    set_wanting(10, false);
    assert!(!wants_text(10));
    assert_eq!(typed_char(usize::from(LOW_GRIN)), None);
}

#[test]
fn the_caret_is_made_once_moved_when_it_moves_and_made_again_when_its_size_changes() {
    let mut t = CaretTracker::default();
    assert_eq!(
        t.step(None),
        CaretStep::Keep,
        "nothing wanted, nothing done"
    );
    assert!(!t.is_placed());
    let a = rect(100, 50, 2, 20);
    assert_eq!(t.step(Some(a)), CaretStep::Create(a));
    assert!(t.is_placed());
    assert_eq!(t.step(Some(a)), CaretStep::Keep, "the same rectangle again");
    let moved = rect(112, 50, 2, 20);
    assert_eq!(t.step(Some(moved)), CaretStep::Move(moved));
    assert_eq!(t.step(Some(moved)), CaretStep::Keep);
    let taller = rect(112, 50, 2, 26);
    assert_eq!(t.step(Some(taller)), CaretStep::Create(taller));
    assert_eq!(t.step(None), CaretStep::Remove);
    assert!(!t.is_placed());
    assert_eq!(t.step(None), CaretStep::Keep, "removed once");
    assert_eq!(t.step(Some(a)), CaretStep::Create(a), "and made again");
}

#[test]
fn a_run_of_redraws_calls_the_system_only_when_the_rectangle_changed() {
    let mut t = CaretTracker::default();
    // Typing: the same rectangle on three redraws, then it moves twice, with a redraw between.
    let wanted = [
        Some(rect(100, 50, 2, 20)),
        Some(rect(100, 50, 2, 20)),
        Some(rect(100, 50, 2, 20)),
        Some(rect(108, 50, 2, 20)),
        Some(rect(108, 50, 2, 20)),
        Some(rect(116, 50, 2, 20)),
        None,
        None,
    ];
    let calls = wanted
        .into_iter()
        .filter(|w| t.step(*w) != CaretStep::Keep)
        .count();
    // Made, moved, moved, removed.
    assert_eq!(calls, 4);
}

#[test]
fn a_content_has_no_text_no_caret_and_no_motion_unless_it_says_so() {
    assert!(!Gone.wants_text());
    assert_eq!(Gone.caret(), None);
    assert!(!Gone.animating());
}
