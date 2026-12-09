use super::*;
use dbb_launcher::winkey::{Cmd, Trigger};

const LWIN: u32 = 0x5B;
const ESC: u32 = 0x1B;
const CTRL: u32 = 0xA2;
const ALT: u32 = 0xA4;

fn facts(acked: u32) -> Facts {
    Facts {
        active: true,
        panel_open: false,
        acked,
    }
}

fn down(vk: u32, time: u32) -> KeyIn {
    KeyIn {
        vk,
        scan: 0,
        flags: 0,
        up: false,
        repeat: false,
        own: false,
        alt: false,
        ctrl: false,
        shift: false,
        wins_down: 0,
        time,
    }
}

fn up(vk: u32, time: u32) -> KeyIn {
    KeyIn {
        up: true,
        ..down(vk, time)
    }
}

/// A clean Win tap that opens the panel of number 1; the machine is `Opening` afterwards.
fn open_panel(s: &mut WinState) {
    let st = s.key(down(LWIN, 100), facts(0));
    assert!(st.verdict.mask && st.verdict.mouse == MouseHook::Arm && !st.verdict.swallow);
    let st = s.key(up(LWIN, 150), facts(0));
    assert_eq!(
        st.verdict.post,
        Some(Cmd::Open {
            seq: 1,
            trigger: Trigger::WinKey
        })
    );
    s.posted(true);
    assert!(s.is_opening());
}

fn vks(held: &Held) -> Vec<(u32, bool)> {
    use windows::Win32::UI::Input::KeyboardAndMouse::KEYEVENTF_KEYUP;
    held.replay
        .as_ref()
        .expect("a replay")
        .inputs()
        .iter()
        // SAFETY: every input of a batch is a keyboard input.
        .map(|i| unsafe {
            (
                u32::from(i.Anonymous.ki.wVk.0),
                i.Anonymous.ki.dwFlags.contains(KEYEVENTF_KEYUP),
            )
        })
        .collect()
}

#[test]
fn a_launcher_that_was_never_active_is_skipped_and_one_that_was_runs_until_given_back() {
    let mut s = WinState::new(0);
    assert!(!s.runs(false) && s.runs(true));
    s.key(down(0x41, 10), facts(0));
    assert!(s.engaged() && s.runs(false));
    s.give_back(0);
    assert!(!s.engaged() && !s.runs(false));
}

#[test]
fn the_machine_numbers_its_opens_from_the_last_one_of_an_earlier_thread() {
    let mut s = WinState::new(41);
    s.key(down(LWIN, 100), facts(0));
    let st = s.key(up(LWIN, 150), facts(0));
    assert_eq!(
        st.verdict.post,
        Some(Cmd::Open {
            seq: 42,
            trigger: Trigger::WinKey
        })
    );
}

#[test]
fn keys_typed_while_the_panel_opens_are_held_and_a_flush_of_that_open_replays_them_in_order() {
    let mut s = WinState::new(0);
    open_panel(&mut s);
    assert_eq!(s.timer_act(), TimerAct::Start);
    s.set_timer(true);
    assert_eq!(s.timer_act(), TimerAct::Nothing);
    let a = s.key(down(0x41, 200), facts(1));
    assert!(a.verdict.swallow && a.verdict.ahead == Ahead::Hold && a.held.replay.is_none());
    let a = s.key(up(0x41, 230), facts(1));
    assert!(a.verdict.swallow);
    let held = s.on_flush(1);
    assert_eq!(vks(&held), [(0x41, false), (0x41, true)]);
    assert!(!s.is_opening());
    assert_eq!(
        s.timer_act(),
        TimerAct::Stop,
        "the timer goes with the wait"
    );
}

#[test]
fn a_flush_of_an_earlier_open_changes_nothing() {
    let mut s = WinState::new(5);
    open_panel_at(&mut s, 6);
    s.key(down(0x41, 200), facts(6));
    let held = s.on_flush(5);
    assert!(held.replay.is_none() && s.is_opening());
}

/// As [`open_panel`] for a machine that numbers from `seq - 1`.
fn open_panel_at(s: &mut WinState, seq: u32) {
    s.key(down(LWIN, 100), facts(0));
    let st = s.key(up(LWIN, 150), facts(0));
    assert_eq!(
        st.verdict.post,
        Some(Cmd::Open {
            seq,
            trigger: Trigger::WinKey
        })
    );
    s.posted(true);
}

#[test]
fn the_timer_replays_what_is_held() {
    let mut s = WinState::new(0);
    open_panel(&mut s);
    s.key(down(0x42, 200), facts(1));
    let held = s.on_timer();
    assert_eq!(vks(&held), [(0x42, false)]);
    assert!(!s.is_opening());
    assert!(s.on_timer().replay.is_none(), "outside the wait it keeps");
}

#[test]
fn the_event_that_fills_the_buffer_is_swallowed_pushed_first_and_replayed_last() {
    let mut s = WinState::new(0);
    open_panel(&mut s);
    let mut last = None;
    for i in 0..dbb_launcher::typeahead::CAP {
        last = Some(s.key(down(0x41 + (i as u32 % 20), 200), facts(1)));
    }
    let st = last.expect("an event");
    assert!(st.verdict.swallow && st.verdict.ahead == Ahead::Flush);
    let sent = vks(&st.held);
    assert_eq!(sent.len(), dbb_launcher::typeahead::CAP);
    assert_eq!(sent[sent.len() - 1], (0x41 + 31 % 20, false));
    assert!(!s.is_opening());
}

#[test]
fn a_shortcut_key_drops_the_held_keys_and_counts_them() {
    let mut s = WinState::new(0);
    open_panel(&mut s);
    s.key(down(0x41, 200), facts(1));
    s.key(down(0x42, 210), facts(1));
    let st = s.key(
        KeyIn {
            alt: true,
            ..down(ALT, 300)
        },
        facts(1),
    );
    assert_eq!(st.verdict.ahead, Ahead::Drop);
    assert_eq!(st.held.lost, 2);
    assert!(st.held.replay.is_none() && !s.is_opening());
}

#[test]
fn a_refused_open_post_forgets_the_open_and_the_next_win_press_is_windows() {
    let mut s = WinState::new(0);
    s.key(down(LWIN, 100), facts(0));
    s.key(up(LWIN, 150), facts(0));
    s.posted(false);
    assert!(!s.is_opening());
    let st = s.key(down(LWIN, 400), facts(0));
    assert_eq!(
        st.verdict,
        Verdict::PASS,
        "no mask, no arm: Windows' Start, once"
    );
}

#[test]
fn ctrl_esc_is_swallowed_and_opens() {
    let mut s = WinState::new(0);
    let ctrl = s.key(
        KeyIn {
            ctrl: true,
            ..down(CTRL, 90)
        },
        facts(0),
    );
    assert_eq!(ctrl.verdict, Verdict::PASS);
    let esc = s.key(
        KeyIn {
            ctrl: true,
            ..down(ESC, 100)
        },
        facts(0),
    );
    assert!(esc.verdict.swallow);
    assert_eq!(
        esc.verdict.post,
        Some(Cmd::Open {
            seq: 1,
            trigger: Trigger::CtrlEsc
        })
    );
    s.posted(true);
    let up = s.key(up(ESC, 140), facts(0));
    assert!(up.verdict.swallow, "the Esc up is swallowed too");
    assert!(s.is_opening());
}

#[test]
fn the_auto_repeat_of_a_swallowed_key_is_a_repeat_though_the_system_never_saw_it_go_down() {
    // A swallowed down never reaches `GetAsyncKeyState`, so every repeat of it arrives with `repeat == false`.
    let mut s = WinState::new(0);
    let ctrl_esc = |time| KeyIn {
        ctrl: true,
        ..down(ESC, time)
    };
    let first = s.key(ctrl_esc(100), facts(0));
    assert!(first.verdict.post.is_some() && first.verdict.swallow);
    s.posted(true);
    for time in [530, 560, 590] {
        let again = s.key(ctrl_esc(time), facts(1));
        assert!(
            again.verdict.swallow,
            "a repeat of a swallowed key stays swallowed"
        );
        assert_eq!(
            again.verdict.post, None,
            "no second post: the panel does not flicker"
        );
    }
    s.key(up(ESC, 700), facts(1));
    // After the release the next press is a new one again.
    let next = s.key(ctrl_esc(900), facts(1));
    assert!(next.verdict.post.is_some(), "a new press toggles");
}

#[test]
fn a_key_that_passed_is_never_taken_for_a_repeat() {
    let mut s = WinState::new(0);
    s.key(down(0x41, 100), facts(0));
    s.key(up(0x41, 120), facts(0));
    // Ctrl+Esc after plain keys that passed: not a repeat.
    let st = s.key(
        KeyIn {
            ctrl: true,
            ..down(ESC, 200)
        },
        facts(0),
    );
    assert!(st.verdict.post.is_some());
}

#[test]
fn giving_the_keyboard_back_forgets_the_swallowed_keys() {
    let mut s = WinState::new(0);
    let ctrl_esc = |time| KeyIn {
        ctrl: true,
        ..down(ESC, time)
    };
    s.key(ctrl_esc(100), facts(0));
    s.give_back(1);
    let st = s.key(ctrl_esc(300), facts(1));
    assert!(
        st.verdict.post.is_some(),
        "a lost up must not turn a new press into a repeat"
    );
}

#[test]
fn a_lost_esc_up_costs_no_later_press_once_the_repeat_window_has_passed() {
    let mut s = WinState::new(0);
    let ctrl_esc = |time| KeyIn {
        ctrl: true,
        ..down(ESC, time)
    };
    let first = s.key(ctrl_esc(100), facts(0));
    assert!(first.verdict.post.is_some());
    s.posted(true);
    // The Esc up never arrives (the machine is `EscHeld`). A repeat inside the window still is one...
    let again = s.key(ctrl_esc(530), facts(1));
    assert!(again.verdict.swallow && again.verdict.post.is_none());
    // ...a press more than 1100 ms after the last down is a fresh press.
    let fresh = s.key(ctrl_esc(530 + REPEAT_WINDOW_MS + 1), facts(1));
    assert!(fresh.verdict.post.is_some(), "a new press toggles");
}

#[test]
fn a_repeat_refreshes_the_window_and_another_keys_down_ends_it() {
    let mut s = WinState::new(0);
    let ctrl_esc = |time| KeyIn {
        ctrl: true,
        ..down(ESC, time)
    };
    s.key(ctrl_esc(100), facts(0));
    s.posted(true);
    // Repeats each inside the window keep it alive past 1100 ms from the first down.
    for time in [900, 1700, 2500] {
        let again = s.key(ctrl_esc(time), facts(1));
        assert!(again.verdict.post.is_none(), "{time}: still a repeat");
    }
    // Another key's down (a Shift that passes) ends the repeat run: Esc after it is a new press.
    s.key(down(0xA0, 2600), facts(1));
    let fresh = s.key(ctrl_esc(2700), facts(1));
    assert!(fresh.verdict.post.is_some());
}

#[test]
fn a_click_during_the_hold_spoils_the_tap() {
    let mut s = WinState::new(0);
    s.key(down(LWIN, 100), facts(0));
    assert_eq!(s.mouse(Mouse::Button, 120, true), MouseHook::Keep);
    let st = s.key(up(LWIN, 150), facts(0));
    assert_eq!(st.verdict.post, None);
    assert_eq!(st.verdict.mouse, MouseHook::Disarm);
}

#[test]
fn a_mouse_event_with_the_win_key_up_disarms_whatever_the_state() {
    let mut s = WinState::new(0);
    assert_eq!(
        s.mouse(Mouse::Button, 1, false),
        MouseHook::Disarm,
        "no hold"
    );
    s.key(down(LWIN, 100), facts(0));
    assert_eq!(
        s.mouse(Mouse::Button, 110, false),
        MouseHook::Disarm,
        "a hold that ended unseen"
    );
    let st = s.key(up(LWIN, 150), facts(0));
    assert_eq!(st.verdict.post, None, "the machine is idle again");
}

#[test]
fn giving_the_keyboard_back_replays_what_is_held_and_starts_over() {
    let mut s = WinState::new(0);
    open_panel(&mut s);
    s.set_timer(true);
    s.key(down(0x41, 200), facts(1));
    let held = s.give_back(1);
    assert_eq!(vks(&held), [(0x41, false)]);
    assert!(!s.is_opening() && !s.engaged());
    assert_eq!(
        s.timer_act(),
        TimerAct::Nothing,
        "the caller kills the timer, the flag is off"
    );
    // The numbering goes on from the last open.
    s.key(down(LWIN, 500), facts(1));
    let st = s.key(up(LWIN, 520), facts(1));
    assert_eq!(
        st.verdict.post,
        Some(Cmd::Open {
            seq: 2,
            trigger: Trigger::WinKey
        })
    );
}

#[test]
fn the_mouse_hook_is_wanted_only_for_a_hold_that_asked_for_it_and_is_not_over() {
    let mut s = WinState::new(0);
    assert!(!s.mouse_wanted());
    s.key(down(LWIN, 100), facts(0));
    assert!(s.mouse_wanted(), "a clean Win hold arms it");
    s.key(up(LWIN, 150), facts(0));
    assert!(
        !s.mouse_wanted(),
        "the hold ended before ARM_MOUSE reached the loop"
    );
    // A hold ended without the machine seeing its up: the mouse event says so.
    s.key(down(LWIN, 400), facts(1));
    assert!(s.mouse_wanted());
    assert_eq!(s.mouse(Mouse::Button, 410, false), MouseHook::Disarm);
    assert!(!s.mouse_wanted());
    // Giving the keyboard back clears it.
    s.key(down(LWIN, 600), facts(1));
    s.give_back(1);
    assert!(!s.mouse_wanted());
}

#[test]
fn the_win_key_itself_is_never_swallowed() {
    let mut s = WinState::new(0);
    for e in [down(LWIN, 1), up(LWIN, 2), down(LWIN, 3), up(LWIN, 4)] {
        assert!(!s.key(e, facts(0)).verdict.swallow);
    }
}

#[test]
fn win_space_swallows_the_space_down_its_repeats_and_its_up_even_after_a_give_back() {
    const SPACE: u32 = 0x20;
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
