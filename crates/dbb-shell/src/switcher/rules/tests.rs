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
