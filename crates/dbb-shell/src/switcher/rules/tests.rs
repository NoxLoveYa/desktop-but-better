use super::*;

#[test]
fn the_hook_is_installed_when_wanted_and_missing() {
    assert_eq!(plan(true, false, false), Step::Install);
    assert_eq!(plan(true, false, true), Step::Install);
}

#[test]
fn the_hook_is_removed_when_held_and_not_wanted() {
    assert_eq!(plan(false, true, false), Step::Uninstall);
    assert_eq!(plan(false, true, true), Step::Uninstall);
}

#[test]
fn a_hook_that_is_as_wanted_is_left_alone() {
    assert_eq!(plan(true, true, false), Step::Nothing);
    assert_eq!(plan(false, false, false), Step::Nothing);
}

#[test]
fn a_forced_reinstall_replaces_a_held_hook_only_when_it_is_wanted() {
    assert_eq!(plan(true, true, true), Step::Reinstall);
    // The hook is off (a fullscreen app is in front): unlock or a display change must not bring it back.
    assert_eq!(plan(false, false, true), Step::Nothing);
}

#[test]
fn windows_switcher_starting_means_reinstall() {
    assert!(winevent_reinstalls(EVENT_SYSTEM_SWITCHSTART, None));
    assert!(winevent_reinstalls(
        EVENT_SYSTEM_SWITCHSTART,
        Some("Notepad")
    ));
}

#[test]
fn the_foreground_going_to_windows_switcher_means_reinstall() {
    assert!(winevent_reinstalls(
        EVENT_SYSTEM_FOREGROUND,
        Some("XamlExplorerHostIslandWindow")
    ));
}

#[test]
fn any_other_foreground_or_event_does_not() {
    assert!(!winevent_reinstalls(
        EVENT_SYSTEM_FOREGROUND,
        Some("Notepad")
    ));
    assert!(!winevent_reinstalls(EVENT_SYSTEM_FOREGROUND, Some("")));
    assert!(!winevent_reinstalls(EVENT_SYSTEM_FOREGROUND, None));
    // `EVENT_SYSTEM_SWITCHEND`, and an event of another range.
    assert!(!winevent_reinstalls(0x0015, None));
    assert!(!winevent_reinstalls(
        0x8004,
        Some("XamlExplorerHostIslandWindow")
    ));
}

#[test]
fn the_class_match_is_exact() {
    assert!(is_switcher_class("XamlExplorerHostIslandWindow"));
    assert!(!is_switcher_class("xamlexplorerhostislandwindow"));
    assert!(!is_switcher_class("XamlExplorerHostIslandWindowX"));
}

#[test]
fn flags_become_up_and_alt() {
    let k = key_of(VK_TAB, 0x20, 77, (true, false, false));
    assert_eq!((k.vk, k.up, k.alt, k.now), (VK_TAB, false, true, 77));
    assert_eq!((k.shift, k.ctrl, k.win), (true, false, false));
    let k = key_of(0x41, 0x80, 1, (false, true, true));
    assert_eq!((k.up, k.alt), (true, false));
    assert_eq!((k.shift, k.ctrl, k.win), (false, true, true));
    // Other flag bits (extended, injected) change nothing.
    let k = key_of(0x41, 0x01 | 0x10, 1, (false, false, false));
    assert_eq!((k.up, k.alt), (false, false));
}

#[test]
fn only_the_hooks_own_tagged_key_is_its_own() {
    assert!(is_own_key(0x10, MASK_TAG));
    assert!(is_own_key(0x10 | 0x80, MASK_TAG), "the key up");
    // Another program's injected key (a macro tool, a mouse button mapped to Alt+Tab) is input like any other.
    assert!(!is_own_key(0x10, 0));
    assert!(!is_own_key(0x10, MASK_TAG + 1));
    // The tag without the injected flag cannot come from our `SendInput`.
    assert!(!is_own_key(0, MASK_TAG));
}

#[test]
fn the_ladders_tagged_keys_are_its_own_and_only_those() {
    // The Alt tap of the activation ladder (dbb-shell's or the helper's): injected and carrying the ladder's tag.
    assert!(is_own_key(0x10, LADDER_TAG));
    assert!(is_own_key(0x10 | 0x80, LADDER_TAG), "the key up");
    assert_ne!(LADDER_TAG, MASK_TAG);
    // A real key typed in that moment has no injected flag: it is the user's.
    assert!(!is_own_key(0, LADDER_TAG));
    assert!(!is_own_key(0x80, LADDER_TAG));
    // An untagged injected Alt, while an activation runs or not, is another program's input: the hook sees it.
    assert!(!is_own_key(0x10, 0));
}

#[test]
fn only_a_tab_press_needs_the_modifier_states() {
    assert!(needs_modifiers(VK_TAB, 0x20));
    assert!(!needs_modifiers(VK_TAB, 0x80));
    assert!(!needs_modifiers(0x41, 0x20));
}

#[test]
fn all_four_tags_are_own_keys_when_injected_and_only_then() {
    assert_eq!(OWN_TAGS, [MASK_TAG, LADDER_TAG, REPLAY_TAG, SYNTH_TAG]);
    for (i, a) in OWN_TAGS.iter().enumerate() {
        for b in &OWN_TAGS[i + 1..] {
            assert_ne!(a, b, "the tags tell the keys apart");
        }
    }
    for tag in OWN_TAGS {
        assert!(is_own_key(0x10, tag), "{tag:#x}");
        assert!(is_own_key(0x10 | 0x80, tag), "{tag:#x}, the key up");
        assert!(!is_own_key(0, tag), "{tag:#x} without the injected flag");
        assert!(
            !is_own_key(0x80, tag),
            "{tag:#x} up without the injected flag"
        );
        assert!(
            !is_own_key(0x10, tag + 1),
            "{tag:#x} + 1 is another program's"
        );
    }
    assert!(!is_own_key(0x10, 0));
}

#[test]
fn the_launcher_tags_equal_the_ones_the_rest_of_the_shell_uses() {
    // The mask key and the ladder's Alt tap are defined in two places (`dbb_launcher` cannot see dbb-shell or
    // dbb-activate); a drift would make one machine take our own key for the user's.
    assert_eq!(dbb_launcher::winkey::MASK_TAG, MASK_TAG);
    assert_eq!(dbb_launcher::winkey::LADDER_TAG, dbb_activate::LADDER_TAG);
    assert_eq!(dbb_launcher::winkey::LADDER_TAG, LADDER_TAG);
    assert_eq!(dbb_launcher::winkey::REPLAY_TAG, REPLAY_TAG);
    assert_eq!(dbb_launcher::winkey::SYNTH_TAG, SYNTH_TAG);
}

#[test]
fn windows_start_in_front_reinstalls_only_for_an_active_launcher_and_a_foreground_event() {
    assert!(start_reinstalls(EVENT_SYSTEM_FOREGROUND, true, true));
    assert!(!start_reinstalls(EVENT_SYSTEM_FOREGROUND, false, true));
    assert!(!start_reinstalls(EVENT_SYSTEM_FOREGROUND, true, false));
    assert!(!start_reinstalls(EVENT_SYSTEM_SWITCHSTART, true, true));
}

#[test]
fn the_win_machines_input_carries_the_flags_and_the_physical_states() {
    let phys = Physical {
        repeat: true,
        wins_down: 2,
        ctrl: true,
        shift: false,
    };
    let k = win_key_in(0x5B, 0x15B, 0x01 | 0x20, 900, phys);
    assert_eq!((k.vk, k.scan, k.flags, k.time), (0x5B, 0x15B, 0x21, 900));
    assert_eq!((k.up, k.alt, k.own), (false, true, false));
    assert_eq!(
        (k.repeat, k.wins_down, k.ctrl, k.shift),
        (true, 2, true, false)
    );
    let up = win_key_in(0x41, 0x1E, 0x80, 5, Physical::default());
    assert!(up.up && !up.alt && !up.repeat && up.wins_down == 0);
}

#[test]
fn the_physical_states_are_read_for_a_down_only() {
    assert!(needs_physical(0));
    assert!(needs_physical(0x20));
    assert!(!needs_physical(0x80));
}

#[test]
fn the_scoped_mouse_hook_reports_button_downs_and_wheel_turns_only() {
    for down in [0x0201, 0x0204, 0x0207, 0x020B] {
        assert_eq!(mouse_event(down), Some(Mouse::Button), "{down:#x}");
    }
    for wheel in [0x020A, 0x020E] {
        assert_eq!(mouse_event(wheel), Some(Mouse::Wheel), "{wheel:#x}");
    }
    // A move, and the releases of the buttons.
    for other in [0x0200, 0x0202, 0x0205, 0x0208, 0x020C] {
        assert_eq!(mouse_event(other), None, "{other:#x}");
    }
}
