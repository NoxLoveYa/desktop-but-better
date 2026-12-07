use super::*;

#[test]
fn a_topmost_window_stays_topmost_and_a_normal_one_stays_normal() {
    assert!(stays_topmost(WS_EX_TOPMOST.0 | 0x80));
    assert!(!stays_topmost(0x80));
}

#[test]
fn the_keys_carry_the_ladders_tag_and_follow_the_sequence_order() {
    for alt_held in [false, true] {
        let seq = inject::sequence(alt_held);
        for &(vk, up) in seq {
            let input = key(vk, up);
            // SAFETY: `key` fills the keyboard member of the union.
            let ki = unsafe { input.Anonymous.ki };
            assert_eq!(input.r#type, INPUT_KEYBOARD);
            assert_eq!(ki.wVk, VIRTUAL_KEY(vk));
            assert_eq!(ki.dwFlags.0 & KEYEVENTF_KEYUP.0 != 0, up);
            assert_eq!(
                ki.dwExtraInfo, LADDER_TAG,
                "the hook skips these by the tag"
            );
        }
    }
}

#[test]
fn a_key_state_is_down_when_its_high_bit_is_set() {
    assert!(is_down(i16::MIN));
    assert!(is_down(-1));
    // Only the "pressed since the last call" bit: not down.
    assert!(!is_down(1));
    assert!(!is_down(0));
}

#[test]
fn a_pause_is_about_a_millisecond_and_the_worst_wait_is_bounded() {
    // Measured on this PC for docs/window-switching.md 2.5: `Sleep(1)` lasts about 1 ms to one timer tick (15.6 ms) of the
    // system. The bound asserted here is generous; the numbers are in the doc.
    let mut os = WinOs::new();
    let start = std::time::Instant::now();
    for _ in 0..crate::ladder::WAIT_TICKS {
        os.pause();
    }
    let ms = start.elapsed().as_millis();
    assert!(
        (9..400).contains(&ms),
        "{} pauses took {ms} ms",
        crate::ladder::WAIT_TICKS
    );
}
