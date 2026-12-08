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

/// A Win down that starts a hold (what the machine says for a clean press).
const HOLD_DOWN: Verdict = Verdict {
    mask: true,
    tap: Tap::Down,
    mouse: MouseHook::Arm,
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
fn a_mask_key_is_a_tagged_down_and_up() {
    assert_eq!(
        facts(&mask_inputs()),
        [(MASK_VK, 0, 0, MASK_TAG), (MASK_VK, 0, UP, MASK_TAG)]
    );
}

#[test]
fn the_replacement_is_mask_down_mask_up_then_the_win_up_with_the_real_scan_code_all_tagged() {
    for (flags, ext) in [(0x00, 0), (0x01, EXT), (0x80 | 0x01, EXT)] {
        for scan in [0x5B, 0x15B] {
            let win = WinKey {
                vk: 0x5B,
                scan,
                flags,
            };
            let batch = up_inputs(win);
            assert_eq!(
                facts(&batch),
                [
                    (MASK_VK, 0, 0, MASK_TAG),
                    (MASK_VK, 0, UP, MASK_TAG),
                    (VK_LWIN, scan as u16, UP | ext, MASK_TAG),
                ],
                "{flags:#x} scan {scan:#x}"
            );
            // The hook's procedure skips every event of the batch (they come back injected and tagged), so the
            // injected Win up is never swallowed and never reaches the Win machine again.
            for (.., tag) in facts(&batch) {
                assert!(is_own_key(0x10 | 0x80, tag));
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
    assert_eq!(facts(&up_inputs(win))[2], (0x5C, 0x5C, UP | EXT, MASK_TAG));
}

#[test]
fn the_real_up_is_swallowed_only_when_the_system_took_the_whole_batch() {
    let batch = up_inputs(LWIN_KEY);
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
    let mask = mask_inputs();
    let up = lone_up(&mask, 1).expect("the down went in alone");
    assert_eq!(facts(&[up]), [(MASK_VK, 0, UP, MASK_TAG)]);
    let batch = up_inputs(LWIN_KEY);
    let up = lone_up(&batch, 1).expect("the mask down went in alone");
    assert_eq!(facts(&[up]), [(MASK_VK, 0, UP, MASK_TAG)]);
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
    let batch = mask_inputs();
    for taken in 0..=2u32 {
        let mut calls = Vec::new();
        let got = send_balanced(&batch, fake_send(&mut calls, taken));
        assert_eq!(got, taken);
        let want: Vec<Vec<(u16, bool)>> = match taken {
            0 => vec![vec![]],
            1 => vec![vec![(MASK_VK, false)], vec![(MASK_VK, true)]],
            _ => vec![vec![(MASK_VK, false), (MASK_VK, true)]],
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

/// The events Windows receives for a tap, when the system takes `taken` events of each batch (`send_win_mask` with a
/// fake `SendInput`): the real down, then, for the up, the real up if it was not swallowed, and the events injected for
/// it, in the order they went in.
fn tap_stream(taken: u32) -> Vec<Seen> {
    let mut out = vec![Seen::WinDown];
    let mut down = Vec::new();
    send_win_mask(
        LWIN_KEY,
        HOLD_DOWN,
        || true,
        |b| send_balanced(b, |b| take(&mut down, b, taken)),
    );
    out.extend(down);
    let mut up = Vec::new();
    let swallow = send_win_mask(
        LWIN_KEY,
        HOLD_UP,
        || true,
        |b| send_balanced(b, |b| take(&mut up, b, taken)),
    );
    if !swallow {
        out.push(Seen::WinUp { injected: false });
    }
    out.extend(up);
    out
}

#[test]
fn whatever_the_system_takes_exactly_one_win_up_reaches_windows_and_every_mask_down_has_its_up() {
    for taken in 0..=3 {
        let stream = tap_stream(taken);
        let ups = stream
            .iter()
            .filter(|e| matches!(e, Seen::WinUp { .. }))
            .count();
        assert_eq!(ups, 1, "taken {taken}: {stream:?}");
        let count = |want: Seen| stream.iter().filter(|e| **e == want).count();
        assert_eq!(
            count(Seen::MaskDown),
            count(Seen::MaskUp),
            "taken {taken}: a mask key stays down: {stream:?}"
        );
        if taken >= 3 {
            assert_eq!(stream.last(), Some(&Seen::WinUp { injected: true }));
        } else {
            assert!(
                stream.contains(&Seen::WinUp { injected: false }),
                "taken {taken}: the real up passes: {stream:?}"
            );
        }
    }
}

#[test]
fn a_mask_key_comes_right_before_the_release_when_the_system_takes_the_batch() {
    // Down, the one mask pair of the replacement, the injected up: the down itself was not masked.
    let stream = tap_stream(3);
    assert_eq!(
        stream,
        [
            Seen::WinDown,
            Seen::MaskDown,
            Seen::MaskUp,
            Seen::WinUp { injected: true }
        ]
    );
}

/// `send_win_mask` with a recording `SendInput` that takes everything: the calls (as `[Seen]` of each), the answer.
fn run(v: Verdict, may_replace: bool) -> (Vec<Vec<Seen>>, bool) {
    let mut calls = Vec::new();
    let swallow = send_win_mask(
        LWIN_KEY,
        v,
        || may_replace,
        |b| {
            calls.push(seen(b));
            b.len() as u32
        },
    );
    (calls, swallow)
}

const PAIR: [Seen; 2] = [Seen::MaskDown, Seen::MaskUp];
const REPLACEMENT: [Seen; 3] = [Seen::MaskDown, Seen::MaskUp, Seen::WinUp { injected: true }];

#[test]
fn a_down_that_starts_a_hold_sends_nothing_and_waits_for_its_up() {
    let (calls, swallow) = run(HOLD_DOWN, true);
    assert!(calls.is_empty());
    assert!(!swallow);
}

#[test]
fn a_masked_verdict_that_starts_no_hold_gets_one_pair_at_once_and_ends_the_call() {
    for tap in [Tap::No, Tap::Up] {
        let v = Verdict {
            mask: true,
            tap,
            ..Verdict::PASS
        };
        let (calls, swallow) = run(v, true);
        assert_eq!(calls, [PAIR], "{tap:?}");
        assert!(!swallow, "{tap:?}: the up marker does not replace it");
    }
}

#[test]
fn the_up_of_a_hold_is_replaced_and_swallowed() {
    let (calls, swallow) = run(HOLD_UP, true);
    assert_eq!(calls, [REPLACEMENT]);
    assert!(swallow);
}

#[test]
fn a_refused_replacement_swallows_nothing() {
    let mut calls = 0;
    let swallow = send_win_mask(
        LWIN_KEY,
        HOLD_UP,
        || true,
        |_| {
            calls += 1;
            2
        },
    );
    assert_eq!(calls, 1);
    assert!(!swallow);
}

#[test]
fn an_up_the_launcher_may_no_longer_replace_passes_untouched_and_other_events_never_ask() {
    let (calls, swallow) = run(HOLD_UP, false);
    assert!(calls.is_empty(), "nothing is sent");
    assert!(!swallow);
    for v in [HOLD_DOWN, Verdict::PASS] {
        send_win_mask(LWIN_KEY, v, || panic!("asked at {v:?}"), |_| 0);
    }
}
