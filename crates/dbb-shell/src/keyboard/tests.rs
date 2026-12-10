use dbb_win::keyboard::Kind;
use windows::core::GUID;

use super::*;

const FR: Hkl = 0x040C_040C;
const US: Hkl = 0x0409_0409;
const JP: Hkl = 0x0411_0411;

fn entry(hkl: Hkl, code: &str, name: &str) -> Entry {
    Entry {
        kind: Kind::Layout,
        langid: (hkl & 0xFFFF) as u16,
        hkl,
        clsid: GUID::zeroed(),
        profile: GUID::zeroed(),
        code: code.into(),
        language: String::new(),
        name: name.into(),
    }
}

fn state(entries: Vec<Entry>) -> State {
    State {
        entries,
        tsf: true,
        per_window: false,
    }
}

fn two() -> State {
    state(vec![
        entry(FR, "FR", "French"),
        entry(US, "EN", "United States-International with a long name"),
    ])
}

// --- the foreground window the layout is read from ---------------------------------------------------------------

#[test]
fn a_foreground_window_of_another_program_is_the_one_the_layout_is_read_from() {
    assert_eq!(next_foreground(5, 9, false), 9);
    assert_eq!(next_foreground(0, 9, false), 9);
}

#[test]
fn our_own_windows_never_become_the_one_the_layout_is_read_from() {
    // The popover the user clicked in, a bar, the launcher: the app the user came from stays.
    assert_eq!(next_foreground(5, 9, true), 5);
    assert_eq!(next_foreground(0, 9, true), 0);
}

#[test]
fn no_foreground_window_keeps_the_last_one() {
    assert_eq!(next_foreground(5, 0, false), 5);
    assert_eq!(next_foreground(5, 0, true), 5);
}

// --- the text ----------------------------------------------------------------------------------------------------

#[test]
fn one_input_method_or_none_hides_the_item() {
    assert_eq!(
        item_for(&state(vec![]), Some(FR), KeyboardLabel::Code),
        None
    );
    let one = state(vec![entry(FR, "FR", "French")]);
    assert_eq!(item_for(&one, Some(FR), KeyboardLabel::Code), None);
    assert_eq!(item_for(&one, Some(FR), KeyboardLabel::Name), None);
}

#[test]
fn two_input_methods_show_the_code_of_the_current_one() {
    assert_eq!(
        item_for(&two(), Some(US), KeyboardLabel::Code).as_deref(),
        Some("EN")
    );
    assert_eq!(
        item_for(&two(), Some(FR), KeyboardLabel::Code).as_deref(),
        Some("FR")
    );
}

#[test]
fn a_layout_that_is_not_in_the_list_shows_its_language() {
    // The Japanese layout an app loaded: no entry, the language id's own code.
    let text = item_for(&two(), Some(JP), KeyboardLabel::Code).unwrap();
    assert_eq!(text.to_uppercase(), text);
    assert!(!text.is_empty());
}

#[test]
fn a_layout_that_could_not_be_read_shows_the_first_entry() {
    assert_eq!(
        item_for(&two(), None, KeyboardLabel::Code).as_deref(),
        Some("FR")
    );
}

#[test]
fn the_name_label_shows_the_layout_name_cut_at_eighteen_characters() {
    assert_eq!(
        item_for(&two(), Some(FR), KeyboardLabel::Name).as_deref(),
        Some("French")
    );
    let long = item_for(&two(), Some(US), KeyboardLabel::Name).unwrap();
    assert_eq!(long.chars().count(), NAME_CHARS);
    assert_eq!(long, "United States-Int…");
    // Exactly eighteen stays whole.
    assert_eq!(cut("123456789012345678"), "123456789012345678");
    assert_eq!(cut("1234567890123456789"), "12345678901234567…");
}

#[test]
fn a_nameless_entry_shows_its_code_under_the_name_label() {
    let s = state(vec![entry(FR, "FR", ""), entry(US, "EN", "English")]);
    assert_eq!(
        item_for(&s, Some(FR), KeyboardLabel::Name).as_deref(),
        Some("FR")
    );
}

// --- the switch of a pick ----------------------------------------------------------------------------------------

#[test]
fn a_changed_layout_ends_the_follow_up() {
    assert!(settled(Some(FR), Some(US)));
    assert!(!settled(Some(FR), Some(FR)));
    // The window is gone: nothing to judge, nothing more tried.
    assert!(settled(Some(FR), None));
}

#[test]
fn a_change_at_the_first_read_needs_no_second_one() {
    for how in [
        (Method::Post, false, false),
        (Method::Post, false, true),
        (Method::Tsf, false, true),
    ] {
        assert_eq!(after_reread(Stage::First, true, how), Followup::Done);
        assert_eq!(after_reread(Stage::Second, true, how), Followup::Done);
    }
}

#[test]
fn no_change_at_the_first_read_waits_for_the_second() {
    for how in [
        (Method::Post, false, false),
        (Method::Post, true, true),
        (Method::Tsf, false, true),
    ] {
        assert_eq!(after_reread(Stage::First, false, how), Followup::Wait);
    }
}

#[test]
fn no_change_at_the_second_read_retries_only_an_elevated_post_in_global_mode() {
    // A post to an elevated window in global mode: B once.
    assert_eq!(
        after_reread(Stage::Second, false, (Method::Post, false, true)),
        Followup::Retry(Method::Tsf)
    );
    // Per-window mode, a normal window, a TIP, a local switch: nothing more.
    for how in [
        (Method::Post, true, true),
        (Method::Post, false, false),
        (Method::Tsf, false, true),
        (Method::Tsf, false, false),
    ] {
        assert_eq!(after_reread(Stage::Second, false, how), Followup::GiveUp);
    }
}

// --- the hand-over of a pick -------------------------------------------------------------------------------------

/// A fake `apply`: records the methods it was asked for and refuses the ones in `refused`.
fn fake<'a>(
    refused: &'static [Method],
    tried: &'a mut Vec<Method>,
) -> impl FnMut(Method) -> Result<(), String> + 'a {
    move |m| {
        tried.push(m);
        if refused.contains(&m) {
            Err("PostMessageW: access denied".to_string())
        } else {
            Ok(())
        }
    }
}

#[test]
fn a_first_try_that_goes_through_is_the_only_one() {
    let mut tried = vec![];
    let got = hand_over(fake(&[], &mut tried), (Method::Post, false, true));
    assert_eq!(got, Ok(Method::Post));
    assert_eq!(tried, [Method::Post]);
}

#[test]
fn a_post_refused_by_an_elevated_window_in_global_mode_goes_to_activation_at_once() {
    let mut tried = vec![];
    let got = hand_over(
        fake(&[Method::Post], &mut tried),
        (Method::Post, false, true),
    );
    assert_eq!(got, Ok(Method::Tsf));
    assert_eq!(tried, [Method::Post, Method::Tsf]);
}

#[test]
fn a_refused_post_is_final_for_a_normal_window_and_in_per_window_mode() {
    for how in [(Method::Post, false, false), (Method::Post, true, true)] {
        let mut tried = vec![];
        let got = hand_over(fake(&[Method::Post], &mut tried), how);
        assert!(got.is_err(), "{how:?}");
        assert_eq!(tried, [Method::Post], "{how:?}");
    }
}

#[test]
fn a_refused_activation_gives_the_error_and_is_not_tried_again() {
    let mut tried = vec![];
    let got = hand_over(
        fake(&[Method::Post, Method::Tsf], &mut tried),
        (Method::Post, false, true),
    );
    assert!(got.is_err());
    assert_eq!(tried, [Method::Post, Method::Tsf]);
}
