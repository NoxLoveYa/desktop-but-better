use super::*;

fn hk(mods: u32, vk: u32) -> Option<Hotkey> {
    Some(Hotkey { mods, vk })
}

#[test]
fn the_examples_of_the_spec_parse() {
    assert_eq!(parse("Ctrl+Alt+M"), hk(MOD_CONTROL | MOD_ALT, 0x4D));
    assert_eq!(parse("Pause"), hk(0, 0x13));
    assert_eq!(parse("F13"), hk(0, 0x7C));
    assert_eq!(parse("ScrollLock"), hk(0, 0x91));
}

#[test]
fn case_spaces_and_the_order_of_the_modifiers_do_not_matter() {
    let want = hk(MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_WIN, 0x4D);
    for text in [
        "Ctrl+Alt+Shift+Win+M",
        "win+shift+alt+ctrl+m",
        "CTRL+ALT+SHIFT+WIN+M",
        " Shift + Win + Ctrl + Alt + m ",
        "Control+Alt+Shift+Win+M",
    ] {
        assert_eq!(parse(text), want, "{text}");
    }
}

#[test]
fn letters_digits_and_the_named_keys_have_their_codes() {
    assert_eq!(parse("a"), hk(0, 0x41));
    assert_eq!(parse("Z"), hk(0, 0x5A));
    assert_eq!(parse("0"), hk(0, 0x30));
    assert_eq!(parse("9"), hk(0, 0x39));
    for (text, vk) in [
        ("Insert", 0x2D),
        ("Home", 0x24),
        ("End", 0x23),
        ("PageUp", 0x21),
        ("PageDown", 0x22),
        ("pageup", 0x21),
    ] {
        assert_eq!(parse(text), hk(0, vk), "{text}");
    }
}

#[test]
fn f1_to_f24_are_the_function_keys_and_f13_to_f24_work_for_a_mouse_button() {
    for n in 1..=24u32 {
        assert_eq!(parse(&format!("F{n}")), hk(0, 0x70 + n - 1), "F{n}");
        assert_eq!(parse(&format!("f{n}")), hk(0, 0x70 + n - 1), "f{n}");
    }
    assert_eq!(parse("Shift+F24"), hk(MOD_SHIFT, 0x87));
    assert_eq!(parse("F"), hk(0, 0x46), "a lone F is the letter");
    for text in ["F0", "F25", "F01", "F100", "F-1", "F1.0", "F+1"] {
        assert_eq!(parse(text), None, "{text}");
    }
}

#[test]
fn the_empty_text_is_no_shortcut_and_is_a_valid_value() {
    for text in ["", "   "] {
        assert_eq!(parse(text), None, "{text:?}");
        assert!(is_valid(text), "{text:?}");
    }
}

#[test]
fn junk_is_rejected() {
    for text in [
        "Ctrl",
        "Ctrl+",
        "+M",
        "Ctrl++M",
        "Ctrl+Ctrl+M",
        "Ctrl+control+M",
        "Ctrl+Alt+Alt+M",
        "Ctrl+Foo+M",
        "Foo",
        "MM",
        "10",
        "Ctrl+M+Alt",
        "M+Ctrl",
        "Pause+Pause",
        "Ctrl Alt M",
        "Ctrl-Alt-M",
        "Esc",
        "Space",
        "\u{e9}",
        "Ctrl+\u{e9}",
        "+",
    ] {
        assert_eq!(parse(text), None, "{text:?}");
        assert!(!is_valid(text), "{text:?}");
    }
}
