use super::*;

#[test]
fn start_is_the_core_window_of_its_host_process() {
    assert!(is_start_host("Windows.UI.Core.CoreWindow", "C:\\Windows\\SystemApps\\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\\StartMenuExperienceHost.exe"));
    assert!(is_start_host(
        "Windows.UI.Core.CoreWindow",
        "c:\\windows\\systemapps\\x\\SearchHost.exe"
    ));
    assert!(!is_start_host(
        "Windows.UI.Core.CoreWindow",
        "C:\\Windows\\System32\\ShellExperienceHost.exe"
    ));
    assert!(!is_start_host(
        "Notepad",
        "C:\\Windows\\SystemApps\\StartMenuExperienceHost.exe"
    ));
    assert!(!is_start_host("Windows.UI.Core.CoreWindow", ""));
}

#[test]
fn a_cloaked_start_host_is_closed_not_open_and_a_visible_one_is_open() {
    const HOST: &str = "C:\\Windows\\SystemApps\\x\\SearchHost.exe";
    const CLASS: &str = "Windows.UI.Core.CoreWindow";
    assert_eq!(start_front_of(CLASS, HOST, false), StartFront::Open);
    assert_eq!(start_front_of(CLASS, HOST, true), StartFront::Closed);
    // Not Start's host: cloaked or not, it says nothing about Start.
    for cloaked in [false, true] {
        assert_eq!(start_front_of("Notepad", HOST, cloaked), StartFront::No);
        assert_eq!(start_front_of(CLASS, "", cloaked), StartFront::No);
    }
}

#[test]
fn the_power_menu_keys_are_win_x_pressed_in_order_and_released_in_reverse() {
    let keys: Vec<(u16, bool)> = WIN_X.iter().map(|(k, up)| (k.0, *up)).collect();
    assert_eq!(
        keys,
        [
            (VK_LWIN.0, false),
            (u16::from(b'X'), false),
            (u16::from(b'X'), true),
            (VK_LWIN.0, true)
        ]
    );
}

#[test]
fn the_check_taps_only_when_start_is_missing_and_the_user_has_not_moved_on() {
    // Post went out, nothing changed, Start is not up: tap.
    assert!(tap_needed(Some(7), false, 7));
    // Start came up (or toggled open by the post): no tap.
    assert!(!tap_needed(Some(7), true, 7));
    // The foreground changed since the click (Esc, another app, a menu): the user moved on.
    assert!(!tap_needed(Some(7), false, 8));
    assert!(!tap_needed(Some(7), false, 0));
}

#[test]
fn no_pending_check_means_no_tap() {
    // Start was already open at the click (the post toggled it), a right click, a newer click or a modifier key
    // cancelled the check: `pending` is `None`.
    assert!(!tap_needed(None, false, 7));
    assert!(!tap_needed(None, false, 0));
    // No window in front at the click and still none: that is "unchanged", so a pending check taps.
    assert!(tap_needed(Some(0), false, 0));
}

#[test]
fn cancel_start_drops_the_pending_check_and_finish_takes_it_once() {
    *pending() = Some(5);
    cancel_start();
    assert_eq!(*pending(), None);
    *pending() = Some(5);
    assert_eq!(pending().take(), Some(5));
    assert_eq!(
        pending().take(),
        None,
        "a second timer tick has nothing to check"
    );
}

#[test]
fn a_key_is_down_when_the_high_bit_of_its_state_is_set() {
    assert!(is_down(i16::MIN));
    assert!(is_down(-32767));
    assert!(!is_down(0));
    assert!(!is_down(1), "only the 'pressed since the last call' bit");
}

#[test]
fn shell_execute_succeeds_above_32() {
    assert!(launch_ok(33) && launch_ok(4000));
    assert!(!launch_ok(32) && !launch_ok(31) && !launch_ok(2) && !launch_ok(0));
}

#[test]
fn the_synthetic_keys_of_the_top_bar_carry_the_synth_tag_in_order() {
    // Win+X (the dock's Start right click), the Win tap (the footer's Windows Start fallback), Win+N.
    for keys in [
        &WIN_X[..],
        &[(VK_LWIN, false), (VK_LWIN, true)][..],
        &[
            (VK_LWIN, false),
            (VIRTUAL_KEY(b'N' as u16), false),
            (VIRTUAL_KEY(b'N' as u16), true),
            (VK_LWIN, true),
        ][..],
    ] {
        let inputs = key_inputs(keys);
        assert_eq!(inputs.len(), keys.len());
        for (input, &(vk, up)) in inputs.iter().zip(keys) {
            assert_eq!(input.r#type, INPUT_KEYBOARD);
            // SAFETY: `key_inputs` builds keyboard inputs only.
            let ki = unsafe { input.Anonymous.ki };
            assert_eq!(ki.wVk, vk);
            assert_eq!(
                ki.dwExtraInfo, SYNTH_TAG,
                "every event of the batch is ours"
            );
            assert_eq!(ki.dwFlags == KEYEVENTF_KEYUP, up);
            assert_eq!((ki.wScan, ki.time), (0, 0));
        }
    }
}
