use super::*;

#[test]
fn a_topmost_window_stays_topmost_and_a_normal_one_stays_normal() {
    assert!(stays_topmost(WS_EX_TOPMOST.0 | 0x80));
    assert!(!stays_topmost(0x80));
}

#[test]
fn the_keys_are_untagged_key_events_in_the_sequence_order() {
    let inputs = SEQUENCE.map(|(vk, up)| key(vk, up));
    for (input, (vk, up)) in inputs.iter().zip(SEQUENCE) {
        // SAFETY: `key` fills the keyboard member of the union.
        let ki = unsafe { input.Anonymous.ki };
        assert_eq!(input.r#type, INPUT_KEYBOARD);
        assert_eq!(ki.wVk, VIRTUAL_KEY(vk));
        assert_eq!(ki.dwFlags.0 & KEYEVENTF_KEYUP.0 != 0, up);
        assert_eq!(ki.dwExtraInfo, 0, "no tag: it looks like a typed key");
    }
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
