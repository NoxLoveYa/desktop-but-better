use super::*;
use dbb_launcher::winkey::Tap;

const SPACE: u32 = 0x20;
const W: u32 = 0x57;

/// A Space event as the hook computes it: `repeat` is false (the system never saw a swallowed Space go down), and
/// `wins_down` is the Win key's state at that moment.
fn space(up_: bool, time: u32, wins_down: u8) -> KeyIn {
    KeyIn {
        wins_down,
        ..if up_ {
            up(SPACE, time)
        } else {
            down(SPACE, time)
        }
    }
}

/// Every Space event of a Win+Space is swallowed and never buffered; the Win up is replaced and opens the panel.
fn assert_swallowed_space(s: &mut WinState, k: KeyIn, acked: u32) {
    let st = s.key(k, facts(acked));
    assert!(st.verdict.swallow, "{k:?} must not reach the system");
    assert_eq!(st.verdict.ahead, Ahead::Keep, "{k:?} is never buffered");
    assert_eq!(st.verdict.post, None);
}

/// The Win up of a Win+Space hold is replaced; `opens`: the hold was clean to its end, so it opens the panel (a key
/// released in the middle of the hold spoils that, but the up is replaced all the same).
fn assert_win_up_replaced(s: &mut WinState, time: u32, opens: bool) {
    let st = s.key(up(LWIN, time), facts(0));
    assert_eq!(st.verdict.tap, Tap::Up, "the Win up is replaced");
    let open = Cmd::Open {
        seq: 1,
        trigger: Trigger::WinKey,
    };
    assert_eq!(st.verdict.post, opens.then_some(open));
    s.posted(true);
}

#[test]
fn a_win_space_hold_goes_on_after_the_win_up_without_a_single_space_passing() {
    let mut s = WinState::new(0);
    s.key(down(LWIN, 100), facts(0));
    assert_swallowed_space(&mut s, space(false, 110, 1), 0);
    assert_swallowed_space(&mut s, space(false, 610, 1), 0);
    assert_win_up_replaced(&mut s, 650, true);
    // The Win key is up now: the hook reads `wins_down` 0 and still no repeat flag.
    assert_swallowed_space(&mut s, space(false, 1180, 0), 1);
    assert_swallowed_space(&mut s, space(true, 1250, 0), 1);
    assert!(!s.machine.swallows_space(), "the Space up ended it");
}

#[test]
fn a_win_space_hold_goes_on_after_another_keys_up_and_the_win_up() {
    let mut s = WinState::new(0);
    // W is held before the Win key goes down.
    s.key(down(W, 50), facts(0));
    s.key(down(LWIN, 100), facts(0));
    assert_swallowed_space(&mut s, space(false, 110, 1), 0);
    // W is released mid-hold: its up must not end the Space's repeat run.
    assert!(!s.key(up(W, 140), facts(0)).verdict.swallow);
    assert_swallowed_space(&mut s, space(false, 610, 1), 0);
    // The hold is no clean tap any more (W went up in it): nothing opens, and Windows' Start stays shut.
    assert_win_up_replaced(&mut s, 650, false);
    assert_swallowed_space(&mut s, space(false, 700, 0), 0);
    assert_swallowed_space(&mut s, space(true, 750, 0), 0);
    assert!(!s.machine.swallows_space());
}

#[test]
fn ctrl_esc_goes_on_repeating_after_ctrl_is_released_first() {
    let mut s = WinState::new(0);
    s.key(
        KeyIn {
            ctrl: true,
            ..down(CTRL, 90)
        },
        facts(0),
    );
    let first = s.key(
        KeyIn {
            ctrl: true,
            ..down(ESC, 100)
        },
        facts(0),
    );
    assert!(first.verdict.swallow && first.verdict.post.is_some());
    s.posted(true);
    s.key(up(CTRL, 300), facts(1));
    // Ctrl is up: the Esc repeats arrive without it and are still repeats, not fresh presses that would toggle again.
    for time in [530, 560] {
        let again = s.key(down(ESC, time), facts(1));
        assert!(again.verdict.swallow, "{time}: a repeat stays swallowed");
        assert_eq!(again.verdict.post, None, "{time}: no second post");
    }
    assert!(s.key(up(ESC, 600), facts(1)).verdict.swallow);
}

#[test]
fn a_space_run_after_a_give_back_does_not_put_the_machine_in_charge_of_every_key() {
    let mut s = WinState::new(0);
    s.key(down(LWIN, 100), facts(0));
    assert_swallowed_space(&mut s, space(false, 110, 1), 0);
    s.give_back(0);
    let inactive = Facts {
        active: false,
        ..facts(0)
    };
    assert!(s.runs(false));
    assert!(s.key(space(false, 600, 0), inactive).verdict.swallow);
    assert!(!s.engaged(), "a Space alone is no reason to run on");
    assert!(s.key(space(true, 650, 0), inactive).verdict.swallow);
    assert!(!s.runs(false), "nothing is left to swallow");
}

#[test]
fn win_space_swallows_the_space_down_its_repeats_and_its_up_even_after_a_give_back() {
    let mut s = WinState::new(0);
    s.key(down(LWIN, 100), facts(0));
    let first = KeyIn {
        wins_down: 1,
        ..down(SPACE, 110)
    };
    assert!(s.key(first, facts(0)).verdict.swallow);
    // The caller reads a swallowed Space as a first press; the state knows it is a repeat.
    let again = KeyIn {
        wins_down: 1,
        ..down(SPACE, 150)
    };
    assert!(s.key(again, facts(0)).verdict.swallow);
    // The launcher goes inactive and gives back while the Space is still down.
    s.give_back(0);
    assert!(s.runs(false), "the Space up must not pass alone");
    assert!(s.key(down(SPACE, 200), facts(0)).verdict.swallow);
    assert!(s.key(up(SPACE, 250), facts(0)).verdict.swallow);
    s.give_back(0);
    assert!(!s.runs(false), "nothing is left to swallow");
}
