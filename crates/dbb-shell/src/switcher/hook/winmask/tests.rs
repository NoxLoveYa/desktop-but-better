use dbb_launcher::winkey::{MouseHook, Tap, Verdict};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_KEYBOARD, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE,
};

use super::*;
use crate::switcher::rules::is_own_key;

const VK_LWIN: u16 = 0x5B;
const UP: u32 = KEYEVENTF_KEYUP.0;
const EXT: u32 = KEYEVENTF_EXTENDEDKEY.0;
/// The left Win key as the hook reads its up: the scan code Windows gives it, the extended flag.
const LWIN_KEY: WinKey = WinKey {
    vk: 0x5B,
    scan: 0x5B,
    flags: 0x01 | 0x80,
};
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

/// `(vk, scan, dwFlags exactly, tag)` of each event.
fn facts(inputs: &[INPUT]) -> Vec<(u16, u16, u32, usize)> {
    inputs
        .iter()
        .map(|i| {
            assert_eq!(i.r#type, INPUT_KEYBOARD);
            // SAFETY: only keyboard inputs are built here.
            let ki = unsafe { i.Anonymous.ki };
            assert_eq!(ki.time, 0);
            assert_eq!(ki.dwFlags.0 & KEYEVENTF_SCANCODE.0, 0, "named by vk");
            (ki.wVk.0, ki.wScan, ki.dwFlags.0, ki.dwExtraInfo)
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
            [(k, 0, 0, MASK_TAG), (k, 0, UP, MASK_TAG)]
        );
    }
}

#[test]
fn the_replacement_is_mask_down_mask_up_then_the_win_up_with_the_real_scan_code_all_tagged() {
    for s in ALL {
        let k = s.mask_vk();
        for (flags, ext) in [(0x00, 0), (0x01, EXT), (0x80 | 0x01, EXT)] {
            for scan in [0x5B, 0x15B] {
                let win = WinKey {
                    vk: 0x5B,
                    scan,
                    flags,
                };
                let batch = up_batch(s, win);
                assert_eq!(
                    facts(&batch),
                    [
                        (k, 0, 0, MASK_TAG),
                        (k, 0, UP, MASK_TAG),
                        (VK_LWIN, scan as u16, UP | ext, MASK_TAG),
                    ],
                    "{s:?} {flags:#x} scan {scan:#x}"
                );
                // The hook's procedure skips every event of the batch (they come back injected and tagged), so the
                // injected Win up is never swallowed and never reaches the Win machine again.
                for (.., tag) in facts(&batch) {
                    assert!(is_own_key(0x10 | 0x80, tag));
                }
            }
        }
    }
}

#[test]
fn the_right_win_key_is_replaced_by_its_own_up() {
    let win = WinKey {
        vk: 0x5C,
        scan: 0x5C,
        flags: 0x01,
    };
    assert_eq!(
        facts(&up_batch(Strategy::Up, win))[2],
        (0x5C, 0x5C, UP | EXT, MASK_TAG)
    );
}

#[test]
fn the_real_up_is_swallowed_only_when_the_system_took_the_whole_batch() {
    let batch = up_batch(Strategy::Up, LWIN_KEY);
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

#[test]
fn a_lone_key_down_is_closed_by_a_tagged_up_of_the_same_key() {
    let mask = mask_inputs(0xE8);
    let up = lone_up(&mask, 1).expect("the down went in alone");
    assert_eq!(facts(&[up]), [(0xE8, 0, UP, MASK_TAG)]);
    let batch = up_batch(Strategy::Up, LWIN_KEY);
    let up = lone_up(&batch, 1).expect("the mask down went in alone");
    assert_eq!(facts(&[up]), [(0xE8, 0, UP, MASK_TAG)]);
    for taken in [0, 2, 3] {
        assert!(lone_up(&mask, taken).is_none(), "taken {taken}");
        assert!(lone_up(&batch, taken).is_none(), "taken {taken}");
    }
    assert!(
        lone_up(&mask[1..], 1).is_none(),
        "an up taken alone leaves nothing down"
    );
    assert!(lone_up(&[], 1).is_none());
}

/// A `SendInput` that takes `taken` events of a first call (all of a later, lone-up call), logging every call.
fn fake_send(calls: &mut Vec<Vec<(u16, bool)>>, taken: u32) -> impl FnMut(&[INPUT]) -> u32 + '_ {
    move |b| {
        let n = if calls.is_empty() {
            taken.min(b.len() as u32)
        } else {
            b.len() as u32
        };
        calls.push(
            facts(&b[..n as usize])
                .into_iter()
                .map(|(vk, _, flags, _)| (vk, flags & UP != 0))
                .collect(),
        );
        n
    }
}

#[test]
fn a_partial_send_that_took_only_a_down_sends_its_up_in_a_second_call() {
    let batch = mask_inputs(0xE8);
    for taken in 0..=2u32 {
        let mut calls = Vec::new();
        let got = send_balanced(&batch, fake_send(&mut calls, taken));
        assert_eq!(got, taken);
        let want: Vec<Vec<(u16, bool)>> = match taken {
            0 => vec![vec![]],
            1 => vec![vec![(0xE8, false)], vec![(0xE8, true)]],
            _ => vec![vec![(0xE8, false), (0xE8, true)]],
        };
        assert_eq!(calls, want, "taken {taken}");
    }
}

/// What Windows sees of one Win tap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    WinDown,
    WinUp { injected: bool },
    MaskDown,
    MaskUp,
}

fn seen(inputs: &[INPUT]) -> Vec<Seen> {
    facts(inputs)
        .into_iter()
        .map(|(vk, _, flags, _)| match (vk, flags & UP != 0) {
            (VK_LWIN, true) => Seen::WinUp { injected: true },
            (_, true) => Seen::MaskUp,
            (_, false) => Seen::MaskDown,
        })
        .collect()
}

/// A `SendInput` that takes `taken` events of a batch (the one event of a lone up always) and logs them in `log`.
fn take(log: &mut Vec<Seen>, b: &[INPUT], taken: u32) -> u32 {
    let n = if b.len() == 1 {
        1
    } else {
        taken.min(b.len() as u32)
    };
    log.extend(seen(&b[..n as usize]));
    n
}

/// The events Windows receives for a tap under `s`, when the system takes `taken` events of each batch (`send_win_mask`
/// with a fake `SendInput`): the real down, the mask of the down, then, for the up, the real up if it was not swallowed,
/// and the events injected for it, in the order they went in.
fn tap_stream(s: Strategy, taken: u32) -> Vec<Seen> {
    let mut out = vec![Seen::WinDown];
    let mut down = Vec::new();
    send_win_mask(
        s,
        LWIN_KEY,
        HOLD_DOWN,
        false,
        || true,
        |b| send_balanced(b, |b| take(&mut down, b, taken)),
    );
    out.extend(down);
    let mut up = Vec::new();
    let sent = send_win_mask(
        s,
        LWIN_KEY,
        HOLD_UP,
        false,
        || true,
        |b| send_balanced(b, |b| take(&mut up, b, taken)),
    );
    if !sent.swallow {
        out.push(Seen::WinUp { injected: false });
    }
    out.extend(up);
    out
}

#[test]
fn whatever_the_system_takes_exactly_one_win_up_reaches_windows_and_every_mask_down_has_its_up() {
    for s in ALL {
        for taken in 0..=3 {
            let stream = tap_stream(s, taken);
            let ups = stream
                .iter()
                .filter(|e| matches!(e, Seen::WinUp { .. }))
                .count();
            assert_eq!(ups, 1, "{s:?} taken {taken}: {stream:?}");
            let count = |want: Seen| stream.iter().filter(|e| **e == want).count();
            assert_eq!(
                count(Seen::MaskDown),
                count(Seen::MaskUp),
                "{s:?} taken {taken}: a mask key stays down: {stream:?}"
            );
            let whole = replaces_up(s, HOLD_UP) && taken >= 3;
            if whole {
                assert_eq!(
                    stream.last(),
                    Some(&Seen::WinUp { injected: true }),
                    "{s:?}: {stream:?}"
                );
            } else {
                assert!(
                    stream.contains(&Seen::WinUp { injected: false }),
                    "{s:?} taken {taken}: the real up passes: {stream:?}"
                );
            }
        }
    }
}

#[test]
fn a_mask_key_comes_right_before_the_release_when_the_system_takes_the_batch() {
    for s in ALL {
        let stream = tap_stream(s, 3);
        let n = stream.len();
        assert!(
            stream[..n - 1].contains(&Seen::MaskDown),
            "{s:?}: no mask before the Win up"
        );
        if matches!(s, Strategy::Up | Strategy::Both) {
            assert_eq!(
                &stream[n - 3..n - 1],
                [Seen::MaskDown, Seen::MaskUp],
                "{s:?}"
            );
        }
        if s == Strategy::Up {
            // Down, the one mask pair of the replacement, the injected up: the down itself was not masked.
            assert_eq!(stream.len(), 4, "{stream:?}");
        }
    }
}

/// `send_win_mask` with a recording `SendInput` that takes everything: the calls (as `[Seen]` of each), the answer.
fn run(s: Strategy, v: Verdict, masked: bool, may_replace: bool) -> (Vec<Vec<Seen>>, Sent) {
    let mut calls = Vec::new();
    let sent = send_win_mask(
        s,
        LWIN_KEY,
        v,
        masked,
        || may_replace,
        |b| {
            calls.push(seen(b));
            b.len() as u32
        },
    );
    (calls, sent)
}

const PAIR: [Seen; 2] = [Seen::MaskDown, Seen::MaskUp];
const REPLACEMENT: [Seen; 3] = [Seen::MaskDown, Seen::MaskUp, Seen::WinUp { injected: true }];

#[test]
fn a_down_mask_is_one_pair_and_ends_the_call_without_touching_the_up() {
    for s in [Strategy::Down, Strategy::Both, Strategy::VkFf] {
        let (calls, sent) = run(s, HOLD_DOWN, true, true);
        assert_eq!(calls, [PAIR], "{s:?}");
        assert_eq!(
            sent,
            Sent {
                swallow: false,
                press_masked: true
            },
            "{s:?}"
        );
    }
    // A verdict that asks for the mask and carries the up marker still gets only the mask: the early return.
    let both = Verdict {
        mask: true,
        ..HOLD_UP
    };
    let (calls, sent) = run(Strategy::Both, both, false, true);
    assert_eq!(calls, [PAIR]);
    assert!(!sent.swallow);
    // Under `up` the down sends nothing, and the press is not masked yet.
    let (calls, sent) = run(Strategy::Up, HOLD_DOWN, true, true);
    assert!(calls.is_empty());
    assert_eq!(
        sent,
        Sent {
            swallow: false,
            press_masked: false
        },
        "a new press starts unmasked"
    );
}

#[test]
fn a_hold_less_press_is_masked_at_once_and_a_refused_mask_leaves_the_press_unmasked() {
    let (calls, sent) = run(Strategy::Up, CTRL_WIN, false, true);
    assert_eq!(calls, [PAIR]);
    assert!(!sent.swallow);
    let mut calls = 0;
    let sent = send_win_mask(
        Strategy::Down,
        LWIN_KEY,
        HOLD_DOWN,
        true,
        || true,
        |_| {
            calls += 1;
            0
        },
    );
    assert_eq!((calls, sent.press_masked, sent.swallow), (1, false, false));
}

#[test]
fn the_both_strategy_masks_the_down_and_replaces_the_up() {
    let (calls, _) = run(Strategy::Both, HOLD_DOWN, false, true);
    assert_eq!(calls, [PAIR]);
    let (calls, sent) = run(Strategy::Both, HOLD_UP, true, true);
    assert_eq!(calls, [REPLACEMENT]);
    assert_eq!(
        sent,
        Sent {
            swallow: true,
            press_masked: true
        }
    );
}

#[test]
fn the_up_is_replaced_under_up_and_the_press_counts_as_masked() {
    let (calls, sent) = run(Strategy::Up, HOLD_UP, false, true);
    assert_eq!(calls, [REPLACEMENT]);
    assert_eq!(
        sent,
        Sent {
            swallow: true,
            press_masked: true
        }
    );
    // A refused batch: the real up passes, and what the press had stays.
    let mut calls = 0;
    let sent = send_win_mask(
        Strategy::Up,
        LWIN_KEY,
        HOLD_UP,
        false,
        || true,
        |_| {
            calls += 1;
            2
        },
    );
    assert_eq!(calls, 1);
    assert_eq!(
        sent,
        Sent {
            swallow: false,
            press_masked: false
        }
    );
}

#[test]
fn an_up_the_launcher_may_no_longer_replace_passes_untouched_and_other_events_never_ask() {
    for s in [Strategy::Up, Strategy::Both] {
        let (calls, sent) = run(s, HOLD_UP, true, false);
        assert!(calls.is_empty(), "{s:?}: nothing is sent");
        assert_eq!(
            sent,
            Sent {
                swallow: false,
                press_masked: true
            },
            "{s:?}"
        );
    }
    for s in ALL {
        for v in [HOLD_DOWN, CTRL_WIN, Verdict::PASS] {
            send_win_mask(s, LWIN_KEY, v, false, || panic!("asked at {v:?}"), |_| 0);
        }
    }
    for v in [Verdict::PASS, HOLD_UP] {
        let sent = send_win_mask(Strategy::Down, LWIN_KEY, v, true, || panic!("asked"), |_| 0);
        assert_eq!((sent.swallow, sent.press_masked), (false, true));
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
