use super::*;
use windows::Win32::UI::WindowsAndMessaging::{WM_CHAR, WM_MOUSEMOVE};

#[test]
fn the_buttons_decode_to_primary_non_primary_and_middle_events() {
    let at = |msg| button_event(msg, 5, -7);
    assert_eq!(
        at(WM_LBUTTONDOWN),
        Some(Event::MouseDown {
            x: 5,
            y: -7,
            primary: true
        })
    );
    assert_eq!(
        at(WM_LBUTTONUP),
        Some(Event::MouseUp {
            x: 5,
            y: -7,
            primary: true
        })
    );
    assert_eq!(
        at(WM_RBUTTONDOWN),
        Some(Event::MouseDown {
            x: 5,
            y: -7,
            primary: false
        })
    );
    assert_eq!(
        at(WM_RBUTTONUP),
        Some(Event::MouseUp {
            x: 5,
            y: -7,
            primary: false
        })
    );
    assert_eq!(at(WM_MBUTTONDOWN), Some(Event::MiddleDown { x: 5, y: -7 }));
    assert_eq!(at(WM_MBUTTONUP), Some(Event::MiddleUp { x: 5, y: -7 }));
    assert_eq!(at(WM_MOUSEMOVE), None);
}

#[test]
fn a_content_that_does_not_ask_for_the_middle_button_hears_a_non_primary_click() {
    // What it heard before the middle events existed: `WM_MBUTTON*` was a non-primary `MouseDown` / `MouseUp`.
    let down = button_event(WM_MBUTTONDOWN, 3, 4).unwrap().without_middle();
    let up = button_event(WM_MBUTTONUP, 3, 4).unwrap().without_middle();
    assert_eq!(
        down,
        button_event(WM_RBUTTONDOWN, 3, 4).unwrap(),
        "the same as the right button"
    );
    assert_eq!(up, button_event(WM_RBUTTONUP, 3, 4).unwrap());
    // Everything else passes unchanged.
    for event in [
        Event::Key(0x41),
        Event::Timer,
        Event::AltUp,
        Event::MouseDown {
            x: 1,
            y: 2,
            primary: true,
        },
        Event::Wheel {
            x: 1,
            y: 2,
            delta: 120,
        },
    ] {
        assert_eq!(event.without_middle(), event);
    }
}

#[test]
fn press_release_and_position_cover_the_middle_button_too() {
    let down = Event::MiddleDown { x: 9, y: 8 };
    let up = Event::MiddleUp { x: 9, y: 8 };
    assert!(down.is_press() && !down.is_release());
    assert!(up.is_release() && !up.is_press());
    assert_eq!(down.button_position(), Some((9, 8)));
    assert_eq!(up.button_position(), Some((9, 8)));
    let left = Event::MouseDown {
        x: 1,
        y: 2,
        primary: true,
    };
    assert!(left.is_press());
    assert_eq!(left.button_position(), Some((1, 2)));
    assert_eq!(Event::Timer.button_position(), None);
    assert!(!Event::Key(1).is_press() && !Event::Key(1).is_release());
}

#[test]
fn a_repeated_key_is_told_apart_only_for_a_content_that_asks_for_text() {
    let held = 1isize << 30;
    // A text content hears the repeat as its own event.
    assert_eq!(
        with_repeat(Event::Key(0x0D), held, true),
        Event::KeyRepeat(0x0D)
    );
    assert_eq!(
        with_repeat(Event::Key(0x0D), held | 1, true),
        Event::KeyRepeat(0x0D)
    );
    // A first press (bit 30 clear, whatever the repeat count) is a plain key.
    assert_eq!(with_repeat(Event::Key(0x0D), 1, true), Event::Key(0x0D));
    // Every other content hears a repeat as it always did.
    assert_eq!(with_repeat(Event::Key(0x28), held, false), Event::Key(0x28));
    // Only key events are touched.
    assert_eq!(with_repeat(Event::AltUp, held, true), Event::AltUp);
    assert_eq!(with_repeat(Event::Char('a'), held, true), Event::Char('a'));
}

#[test]
fn plain_keys_are_unchanged_whatever_the_alt_option() {
    for alt in [false, true] {
        assert_eq!(
            key_event(WM_KEYDOWN, 0x09, alt, false),
            Some(Keyed::Event(Event::Key(0x09)))
        );
    }
    // A plain key release is nobody's but `DefWindowProc`'s.
    assert_eq!(key_event(WM_KEYUP, 0x09, true, false), None);
    assert_eq!(key_event(WM_CHAR, 0x41, true, false), None);
}

#[test]
fn without_the_alt_option_alt_messages_go_to_the_system_as_before() {
    assert_eq!(key_event(WM_SYSKEYDOWN, 0x09, false, false), None);
    assert_eq!(key_event(WM_SYSKEYUP, VK_MENU, false, false), None);
    assert_eq!(key_event(WM_KEYUP, VK_MENU, false, false), None);
    assert_eq!(key_event(WM_SYSCHAR, 0x09, false, false), None);
}

#[test]
fn with_the_alt_option_alt_keys_reach_the_content_and_never_the_system() {
    // Alt held: Tab arrives as a system key.
    assert_eq!(
        key_event(WM_SYSKEYDOWN, 0x09, true, false),
        Some(Keyed::Event(Event::Key(0x09)))
    );
    // Releasing Alt: either message, any of the Alt keys.
    for msg in [WM_KEYUP, WM_SYSKEYUP] {
        for vk in [VK_MENU, VK_LMENU, VK_RMENU] {
            assert_eq!(
                key_event(msg, vk, true, false),
                Some(Keyed::Event(Event::AltUp))
            );
        }
    }
    // The rest of the system key traffic is swallowed: no menu, no beep.
    assert_eq!(
        key_event(WM_SYSKEYUP, 0x09, true, false),
        Some(Keyed::Swallow)
    );
    assert_eq!(
        key_event(WM_SYSCHAR, 0x09, true, false),
        Some(Keyed::Swallow)
    );
}

#[test]
fn the_menu_command_never_reaches_the_system_for_a_content_that_takes_the_alt_keys() {
    // SC_KEYMENU, with the low four bits the system sets (the way it was started: Alt, F10, Alt+Space).
    for wp in [0xF100, 0xF101, 0xF10F] {
        assert!(syscommand_swallowed(wp, true, false), "{wp:#x}");
        assert!(
            !syscommand_swallowed(wp, false, false),
            "{wp:#x} without the option"
        );
    }
    // Close, move, size, the screen saver and the system menu's other commands are not touched.
    for wp in [0xF060, 0xF010, 0xF000, 0xF140, 0xF020, 0xF0F0] {
        assert!(!syscommand_swallowed(wp, true, false), "{wp:#x}");
    }
}

#[test]
fn the_menu_command_never_reaches_the_system_for_a_text_popup_either() {
    for wp in [0xF100, 0xF101, 0xF10F] {
        assert!(syscommand_swallowed(wp, false, true), "{wp:#x}");
        assert!(syscommand_swallowed(wp, true, true), "{wp:#x}");
    }
    // Alt+F4 (`SC_CLOSE`) and the other commands stay as they were, for a text popup too.
    for wp in [0xF060, 0xF010, 0xF000, 0xF140, 0xF020, 0xF0F0] {
        assert!(!syscommand_swallowed(wp, false, true), "{wp:#x}");
        assert!(!syscommand_swallowed(wp, true, true), "{wp:#x}");
    }
}

#[test]
fn alt_f4_still_closes_a_popup_that_takes_the_alt_keys() {
    assert_eq!(key_event(WM_SYSKEYDOWN, VK_F4, true, false), None);
}

const VK_F10: u32 = 0x79;

#[test]
fn f10_reaches_a_text_popup_as_a_key_and_never_starts_the_menu_mode() {
    // Shift+F10 is the context menu key: F10 comes as a system key, with or without the Alt option.
    for alt in [false, true] {
        assert_eq!(
            key_event(WM_SYSKEYDOWN, VK_F10, alt, true),
            Some(Keyed::Event(Event::Key(VK_F10))),
            "alt option {alt}"
        );
    }
    // Its release is swallowed too: `DefWindowProc` starts the menu mode from either message.
    assert_eq!(
        key_event(WM_SYSKEYUP, VK_F10, false, true),
        Some(Keyed::Swallow)
    );
}

#[test]
fn every_other_popup_and_every_other_system_key_of_a_text_popup_is_unchanged() {
    // F10 for a popup that does not ask for text, as before.
    assert_eq!(key_event(WM_SYSKEYDOWN, VK_F10, false, false), None);
    assert_eq!(key_event(WM_SYSKEYUP, VK_F10, false, false), None);
    assert_eq!(
        key_event(WM_SYSKEYDOWN, VK_F10, true, false),
        Some(Keyed::Event(Event::Key(VK_F10))),
        "the Alt option took every system key already"
    );
    // A text popup: Alt+F4, Alt+Tab, Alt alone and Alt+letter still go to the system.
    assert_eq!(key_event(WM_SYSKEYDOWN, VK_F4, false, true), None);
    assert_eq!(key_event(WM_SYSKEYDOWN, 0x09, false, true), None);
    assert_eq!(key_event(WM_SYSKEYUP, VK_MENU, false, true), None);
    assert_eq!(key_event(WM_SYSCHAR, 0x41, false, true), None);
    assert_eq!(
        key_event(WM_KEYDOWN, VK_F10, false, true),
        Some(Keyed::Event(Event::Key(VK_F10))),
        "a plain F10 is a key as ever"
    );
}

#[test]
fn a_press_is_passed_on_as_the_button_down_message_of_its_own_button() {
    let down = |primary| Event::MouseDown {
        x: 1,
        y: 2,
        primary,
    };
    assert_eq!(press_for_bar(down(true)), Some((WM_LBUTTONDOWN, 0x1)));
    assert_eq!(press_for_bar(down(false)), Some((WM_RBUTTONDOWN, 0x2)));
    assert_eq!(
        press_for_bar(Event::MiddleDown { x: 1, y: 2 }),
        Some((WM_MBUTTONDOWN, 0x10))
    );
    // Nothing else is a press: a release, a move or a key is not passed on.
    assert_eq!(
        press_for_bar(Event::MouseUp {
            x: 1,
            y: 2,
            primary: true
        }),
        None
    );
    assert_eq!(press_for_bar(Event::MouseMove { x: 1, y: 2 }), None);
    assert_eq!(press_for_bar(Event::Key(0x0D)), None);
}
