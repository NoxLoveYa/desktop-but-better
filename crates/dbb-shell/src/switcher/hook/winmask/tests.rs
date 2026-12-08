use dbb_launcher::winkey::{MouseHook, Tap, Verdict};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_KEYBOARD, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
};

use super::*;
use crate::switcher::rules::is_own_key;

const VK_LWIN: u16 = 0x5B;
const ALL: [Strategy; 4] = [Strategy::Down, Strategy::Up, Strategy::Both, Strategy::VkFf];

/// A Win down that starts a hold (what the machine says for a clean press).
const HOLD_DOWN: Verdict = Verdict {
    mask: true,
    tap: Tap::Down,
    mouse: MouseHook::Arm,
    ..Verdict::PASS
};
/// Ctrl+Win: masked, no hold, no up to wait for.
const CTRL_WIN: Verdict = Verdict {
    mask: true,
    ..Verdict::PASS
};
/// The up of a hold.
const HOLD_UP: Verdict = Verdict {
    tap: Tap::Up,
    mouse: MouseHook::Disarm,
    ..Verdict::PASS
};

/// `(vk, key up, tag, extended)` of each event.
fn facts(inputs: &[INPUT]) -> Vec<(u16, bool, usize, bool)> {
    inputs
        .iter()
        .map(|i| {
            assert_eq!(i.r#type, INPUT_KEYBOARD);
            // SAFETY: only keyboard inputs are built here.
            let ki = unsafe { i.Anonymous.ki };
            assert_eq!((ki.wScan, ki.time), (0, 0));
            (
                ki.wVk.0,
                ki.dwFlags.0 & KEYEVENTF_KEYUP.0 != 0,
                ki.dwExtraInfo,
                ki.dwFlags.0 & KEYEVENTF_EXTENDEDKEY.0 != 0,
            )
        })
        .collect()
}

#[test]
fn the_strategy_names_parse_and_anything_else_is_not_a_strategy() {
    for s in ALL {
        assert_eq!(Strategy::parse(s.name()), Some(s));
    }
    assert_eq!(Strategy::parse("  UP "), Some(Strategy::Up));
    assert_eq!(Strategy::parse("VkFF"), Some(Strategy::VkFf));
    for bad in ["", "dwon", "up,down", "0xFF"] {
        assert_eq!(Strategy::parse(bad), None, "{bad:?}");
    }
}

#[test]
fn the_default_is_up() {
    assert_eq!(Strategy::DEFAULT, Strategy::Up);
}

#[test]
fn only_vkff_uses_the_other_key() {
    for s in ALL {
        let want = if s == Strategy::VkFf { 0xFF } else { 0xE8 };
        assert_eq!(s.mask_vk(), want, "{s:?}");
    }
}

#[test]
fn the_down_mask_is_sent_by_every_strategy_but_up_and_a_hold_less_press_is_always_masked() {
    for s in ALL {
        let key = Some(s.mask_vk());
        let waits = s == Strategy::Up;
        assert_eq!(
            down_mask(s, HOLD_DOWN),
            if waits { None } else { key },
            "{s:?}"
        );
        assert_eq!(
            down_mask(s, CTRL_WIN),
            key,
            "Ctrl+Win has no up to wait for: {s:?}"
        );
        assert_eq!(down_mask(s, HOLD_UP), None, "{s:?}");
        assert_eq!(down_mask(s, Verdict::PASS), None, "{s:?}");
    }
}

#[test]
fn the_up_is_replaced_only_for_the_up_of_a_hold_under_up_and_both() {
    for s in ALL {
        let on = matches!(s, Strategy::Up | Strategy::Both);
        assert_eq!(replaces_up(s, HOLD_UP), on, "{s:?}");
        assert!(!replaces_up(s, HOLD_DOWN), "{s:?}");
        assert!(!replaces_up(s, CTRL_WIN), "{s:?}");
        assert!(!replaces_up(s, Verdict::PASS), "{s:?}");
    }
}

#[test]
fn a_mask_key_is_a_tagged_down_and_up() {
    for s in ALL {
        let k = s.mask_vk();
        assert_eq!(
            facts(&mask_inputs(k)),
            [(k, false, MASK_TAG, false), (k, true, MASK_TAG, false)]
        );
    }
}

#[test]
fn the_replacement_is_mask_down_mask_up_then_the_win_up_all_tagged() {
    for s in ALL {
        let k = s.mask_vk();
        for (flags, ext) in [(0x00, false), (0x01, true), (0x80 | 0x01, true)] {
            let batch = up_batch(s, 0x5B, flags);
            assert_eq!(
                facts(&batch),
                [
                    (k, false, MASK_TAG, false),
                    (k, true, MASK_TAG, false),
                    (VK_LWIN, true, MASK_TAG, ext),
                ],
                "{s:?} {flags:#x}"
            );
            // The hook's procedure skips every event of the batch (they come back injected and tagged), so the
            // injected Win up is never swallowed and never reaches the Win machine again.
            for (.., tag, _) in facts(&batch) {
                assert!(is_own_key(0x10 | 0x80, tag));
            }
        }
    }
}

#[test]
fn the_right_win_key_is_replaced_by_its_own_up() {
    let batch = up_batch(Strategy::Up, 0x5C, 0x01);
    assert_eq!(facts(&batch)[2], (0x5C, true, MASK_TAG, true));
}

#[test]
fn the_real_up_is_swallowed_only_when_the_system_took_the_whole_batch() {
    let batch = up_batch(Strategy::Up, 0x5B, 0x01);
    for taken in 0..=4u32 {
        let mut seen = 0;
        let swallow = replace_up(&batch, |b| {
            seen = b.len();
            taken
        });
        assert_eq!(seen, 3, "one SendInput call carries the whole batch");
        assert_eq!(swallow, taken == 3, "taken {taken}");
    }
}

/// What Windows sees of one Win tap, given the plan for each event: a stream of `(what, injected)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    WinDown,
    WinUp { injected: bool },
    Mask,
}

/// The events Windows receives for a tap under `s`, when the system takes `taken` events of the replacement batch.
fn tap_stream(s: Strategy, taken: u32) -> Vec<Seen> {
    let mut out = vec![Seen::WinDown];
    if down_mask(s, HOLD_DOWN).is_some() {
        out.extend([Seen::Mask, Seen::Mask]);
    }
    if replaces_up(s, HOLD_UP) {
        let batch = up_batch(s, 0x5B, 0x01);
        let swallow = replace_up(&batch, |b| taken.min(b.len() as u32));
        // The events the system took, in order (the batch is [mask, mask, win up]).
        let first = taken.min(3) as usize;
        let sent = [Seen::Mask, Seen::Mask, Seen::WinUp { injected: true }];
        out.extend(&sent[..first]);
        if !swallow {
            out.push(Seen::WinUp { injected: false });
        }
    } else {
        out.push(Seen::WinUp { injected: false });
    }
    out
}

#[test]
fn whatever_the_system_takes_exactly_one_win_up_reaches_windows() {
    for s in ALL {
        for taken in 0..=3 {
            let stream = tap_stream(s, taken);
            let ups = stream
                .iter()
                .filter(|e| matches!(e, Seen::WinUp { .. }))
                .count();
            assert_eq!(ups, 1, "{s:?} taken {taken}: {stream:?}");
            assert_eq!(*stream.last().expect("events"), {
                let injected = replaces_up(s, HOLD_UP) && taken == 3;
                Seen::WinUp { injected }
            });
        }
    }
}

#[test]
fn a_mask_key_comes_right_before_the_release_when_the_system_takes_the_batch() {
    for s in ALL {
        let stream = tap_stream(s, 3);
        let n = stream.len();
        assert!(
            stream[..n - 1].contains(&Seen::Mask),
            "{s:?}: no mask before the Win up"
        );
        if matches!(s, Strategy::Up | Strategy::Both) {
            assert_eq!(&stream[n - 3..n - 1], [Seen::Mask, Seen::Mask], "{s:?}");
        }
        if s == Strategy::Up {
            // Down, the one mask pair of the replacement, the injected up: the down itself was not masked.
            assert_eq!(stream.len(), 4, "{stream:?}");
        }
    }
}

#[test]
fn the_line_of_an_open_names_the_strategy_the_press_and_the_counters() {
    assert_eq!(
        report(7, Strategy::Up, true, 12, 1),
        "launcher: Win open 7: mask strategy up, this press masked yes, mask keys sent 12 (1 failed)"
    );
    assert_eq!(
        report(1, Strategy::VkFf, false, 0, 0),
        "launcher: Win open 1: mask strategy vkff, this press masked no, mask keys sent 0 (0 failed)"
    );
}
