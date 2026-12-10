use std::time::{Duration, Instant};

use windows::core::GUID;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::TextServices::{
    ITfLangBarEventSink, GUID_TFCAT_TIP_KEYBOARD, TF_IPP_FLAG_ENABLED,
    TF_IPP_FLAG_SUBSTITUTEDBYINPUTPROCESSOR, TF_PROFILETYPE_INPUTPROCESSOR,
    TF_PROFILETYPE_KEYBOARDLAYOUT,
};

use super::names::{clean, klid_of, Klid};
use super::switch::{apply, choose, hkl_for, retry, Method};
use super::tsf::{keep, Raw, Sink};
use super::watch::{classify, sink_step, Debounce, Job, SinkStep, Woken, DEBOUNCE};
use super::*;

fn locale(langid: u16, lang: &str, region: &str, abbrev: &str) -> Locale {
    Locale {
        langid,
        lang: lang.into(),
        region: region.into(),
        abbrev: abbrev.into(),
    }
}

fn french() -> Locale {
    locale(0x040C, "fr", "FR", "FRA")
}

fn english_us() -> Locale {
    locale(0x0409, "en", "US", "ENU")
}

fn english_gb() -> Locale {
    locale(0x0809, "en", "GB", "ENG")
}

fn entry(langid: u16, hkl: Hkl) -> Entry {
    Entry {
        kind: Kind::Layout,
        langid,
        hkl,
        clsid: GUID::zeroed(),
        profile: GUID::zeroed(),
        code: String::new(),
        language: String::new(),
        name: String::new(),
    }
}

fn raw(kind: u32, langid: u16, catid: GUID, flags: u32) -> Raw {
    Raw {
        kind,
        langid,
        clsid: GUID::zeroed(),
        profile: GUID::zeroed(),
        catid,
        hkl: 0,
        substitute: 0,
        flags,
    }
}

// --- codes ----------------------------------------------------------------------------------------------------------

#[test]
fn codes_use_the_two_letter_language_in_upper_case() {
    assert_eq!(codes(&[french(), english_us()]), ["FR", "EN"]);
}

#[test]
fn codes_add_the_region_when_the_language_repeats_with_another_locale() {
    assert_eq!(
        codes(&[english_us(), french(), english_gb()]),
        ["EN-US", "FR", "EN-GB"]
    );
}

#[test]
fn codes_number_entries_that_share_a_locale() {
    assert_eq!(
        codes(&[french(), english_us(), french()]),
        ["FR1", "EN", "FR2"]
    );
}

#[test]
fn codes_number_after_the_region_when_both_rules_apply() {
    assert_eq!(
        codes(&[english_us(), english_gb(), english_us()]),
        ["EN-US1", "EN-GB", "EN-US2"]
    );
}

#[test]
fn codes_fall_back_to_the_three_letter_name_without_a_two_letter_one() {
    let hawaiian = locale(0x0475, "", "US", "HAW");
    assert_eq!(codes(&[hawaiian, french()]), ["HAW", "FR"]);
}

#[test]
fn codes_of_an_unknown_locale_use_the_language_id() {
    let unknown = Locale {
        langid: 0x1234,
        ..Locale::default()
    };
    assert_eq!(codes(&[unknown]), ["1234"]);
}

#[test]
fn codes_of_an_empty_list_are_empty() {
    assert!(codes(&[]).is_empty());
}

// --- layout handles -------------------------------------------------------------------------------------------------

#[test]
fn klid_default_layout_is_the_language_id() {
    assert_eq!(klid_of(0x040C_040C), Klid::Hex("0000040C".into()));
}

#[test]
fn klid_layout_id_comes_from_the_high_word() {
    assert_eq!(klid_of(0xF002_0409), Klid::LayoutId(0x002));
}

#[test]
fn klid_device_id_keeps_both_words() {
    assert_eq!(klid_of(0x0001_0409), Klid::Hex("00010409".into()));
}

#[test]
fn input_thread_prefers_the_focus_thread() {
    assert_eq!(input_thread(10, 20), 20);
    assert_eq!(input_thread(10, 0), 10);
}

#[test]
fn match_prefers_equal_handle_then_language() {
    let list = [
        entry(0x040C, 0x040C_040C),
        entry(0x0409, 0x0409_0409),
        entry(0x0409, 0xF002_0409),
    ];
    assert_eq!(match_entry(&list, 0xF002_0409), Some(2));
    assert_eq!(match_entry(&list, 0x0409_0409), Some(1));
    // An IME's handle that no entry carries: the first entry of its language.
    assert_eq!(match_entry(&list, 0xE001_0409), Some(1));
    assert_eq!(match_entry(&list, 0x0411_0411), None);
}

#[test]
fn state_code_of_uses_the_entry_then_the_language_id() {
    let mut fr = entry(0x040C, 0x040C_040C);
    fr.code = "FR2".into();
    let state = State {
        entries: vec![fr, entry(0x0409, 0x0409_0409)],
        tsf: true,
        per_window: false,
    };
    assert_eq!(state.code_of(0x040C_040C), "FR2");
    // Not in the list: the code of its language id.
    assert_eq!(state.code_of(0x0411_0411), "JA");
}

#[test]
fn state_is_shown_with_two_entries_or_more() {
    let mut state = State::default();
    assert!(!state.shown());
    state.entries.push(entry(0x0409, 0x0409_0409));
    assert!(!state.shown());
    state.entries.push(entry(0x040C, 0x040C_040C));
    assert!(state.shown());
}

#[test]
fn shown_reads_the_length_under_the_lock() {
    let shared = Mutex::new(State::default());
    assert!(!shown_in(&shared));
    lock(&shared).entries.push(entry(0x0409, 0x0409_0409));
    assert!(!shown_in(&shared), "one entry: nothing to switch to");
    lock(&shared).entries.push(entry(0x040C, 0x040C_040C));
    assert!(shown_in(&shared));
    lock(&shared).entries.pop();
    assert!(!shown_in(&shared), "the list dropped below two");
}

#[test]
fn the_sink_follows_the_list_length() {
    assert_eq!(sink_step(true, false), SinkStep::Advise);
    assert_eq!(sink_step(false, true), SinkStep::Unadvise);
    assert_eq!(sink_step(true, true), SinkStep::Keep);
    assert_eq!(sink_step(false, false), SinkStep::Keep);
}

// --- the profile filter ---------------------------------------------------------------------------------------------

const ENABLED: u32 = TF_IPP_FLAG_ENABLED;

#[test]
fn keep_takes_an_enabled_layout_with_a_language() {
    assert!(keep(&raw(
        TF_PROFILETYPE_KEYBOARDLAYOUT,
        0x0409,
        GUID::zeroed(),
        ENABLED
    )));
}

#[test]
fn keep_takes_an_enabled_keyboard_tip() {
    assert!(keep(&raw(
        TF_PROFILETYPE_INPUTPROCESSOR,
        0x0411,
        GUID_TFCAT_TIP_KEYBOARD,
        ENABLED
    )));
}

#[test]
fn keep_drops_touch_input_correction() {
    // S1, 2026-12-10: enabled, language 0, a null category.
    assert!(!keep(&raw(
        TF_PROFILETYPE_INPUTPROCESSOR,
        0,
        GUID::zeroed(),
        ENABLED
    )));
    // Language 0 alone is enough to drop it, and so is a category that is not the keyboard's.
    assert!(!keep(&raw(
        TF_PROFILETYPE_INPUTPROCESSOR,
        0,
        GUID_TFCAT_TIP_KEYBOARD,
        ENABLED
    )));
    assert!(!keep(&raw(
        TF_PROFILETYPE_INPUTPROCESSOR,
        0x0409,
        GUID::zeroed(),
        ENABLED
    )));
}

#[test]
fn keep_drops_disabled_and_substituted_profiles() {
    assert!(!keep(&raw(
        TF_PROFILETYPE_KEYBOARDLAYOUT,
        0x0409,
        GUID::zeroed(),
        0
    )));
    assert!(!keep(&raw(
        TF_PROFILETYPE_KEYBOARDLAYOUT,
        0x0409,
        GUID::zeroed(),
        ENABLED | TF_IPP_FLAG_SUBSTITUTEDBYINPUTPROCESSOR
    )));
}

#[test]
fn keep_drops_an_unknown_profile_type() {
    assert!(!keep(&raw(7, 0x0409, GUID_TFCAT_TIP_KEYBOARD, ENABLED)));
}

// --- the language bar sink ------------------------------------------------------------------------------------------

#[test]
fn the_sink_reports_an_item_change_but_not_a_focus_change() {
    let (jobs, queue) = std::sync::mpsc::channel();
    let sink: ITfLangBarEventSink = Sink { jobs }.into();
    // SAFETY: plain calls on an object of this process; the arguments are not read.
    unsafe {
        sink.OnSetFocus(1).unwrap();
        sink.OnSetFocus(2).unwrap();
    }
    assert!(
        queue.try_recv().is_err(),
        "a focus change in any app is no layout change"
    );
    // SAFETY: as above.
    unsafe { sink.OnThreadItemChange(1).unwrap() };
    assert!(matches!(queue.try_recv(), Ok(Job::Layout)));
    assert!(queue.try_recv().is_err());
}

// --- switching ------------------------------------------------------------------------------------------------------

#[test]
fn choose_posts_for_layouts_and_activates_global_tips() {
    assert_eq!(choose(Kind::Layout, false), Method::Post);
    assert_eq!(choose(Kind::Layout, true), Method::Post);
    assert_eq!(choose(Kind::Tip, false), Method::Tsf);
    // Per-window mode: B cannot target one window, so a TIP is posted with its language's handle.
    assert_eq!(choose(Kind::Tip, true), Method::Post);
}

#[test]
fn a_target_without_a_thread_is_not_switched() {
    // A window that is gone has thread 0; reading its focus would read the foreground thread instead.
    let gone = HWND(std::ptr::null_mut());
    let e = apply(gone, &entry(0x040C, 0x040C_040C), Method::Post).unwrap_err();
    assert!(e.contains("no thread"), "{e}");
}

#[test]
fn retry_tries_activation_only_for_an_elevated_target_in_global_mode() {
    assert_eq!(retry(Method::Post, false, true), Some(Method::Tsf));
    assert_eq!(retry(Method::Post, false, false), None);
    assert_eq!(retry(Method::Post, true, true), None);
    assert_eq!(retry(Method::Tsf, false, true), None);
}

#[test]
fn hkl_for_prefers_the_entry_then_the_first_installed_of_its_language() {
    let installed = [0x0409_0409, 0x0411_0411];
    assert_eq!(
        hkl_for(&entry(0x040C, 0x040C_040C), &installed),
        Some(0x040C_040C)
    );
    assert_eq!(hkl_for(&entry(0x0411, 0), &installed), Some(0x0411_0411));
    assert_eq!(hkl_for(&entry(0x0412, 0), &installed), None);
}

// --- names ----------------------------------------------------------------------------------------------------------

#[test]
fn clean_drops_control_characters_trims_and_caps_at_64() {
    assert_eq!(clean("a\u{7}b\n"), "ab");
    assert_eq!(clean("  US \t"), "US");
    assert_eq!(clean(&"x".repeat(100)).chars().count(), 64);
    assert_eq!(clean("\u{0}\u{1f}"), "");
}

// --- the debounce and the wait --------------------------------------------------------------------------------------

#[test]
fn debounce_is_idle_until_touched() {
    let now = Instant::now();
    let mut d = Debounce::default();
    assert_eq!(d.timeout_ms(now), u32::MAX);
    assert!(!d.take_due(now + Duration::from_secs(10)));
}

#[test]
fn debounce_fires_once_300_ms_after_the_change() {
    let t0 = Instant::now();
    let mut d = Debounce::default();
    d.touch(t0);
    assert_eq!(d.timeout_ms(t0), 300);
    assert!(!d.take_due(t0 + DEBOUNCE - Duration::from_millis(1)));
    assert!(d.take_due(t0 + DEBOUNCE));
    // Taken: idle again, nothing fires twice.
    assert!(!d.take_due(t0 + Duration::from_secs(5)));
    assert_eq!(d.timeout_ms(t0 + DEBOUNCE), u32::MAX);
}

#[test]
fn debounce_moves_the_deadline_with_every_change_of_a_burst() {
    let t0 = Instant::now();
    let mut d = Debounce::default();
    d.touch(t0);
    d.touch(t0 + Duration::from_millis(200));
    // 300 ms after the first change is not enough: the second pushed the deadline to 500 ms.
    assert!(!d.take_due(t0 + Duration::from_millis(300)));
    assert_eq!(d.timeout_ms(t0 + Duration::from_millis(300)), 200);
    assert!(d.take_due(t0 + Duration::from_millis(500)));
}

#[test]
fn debounce_timeout_rounds_up_to_whole_milliseconds() {
    let t0 = Instant::now();
    let mut d = Debounce::default();
    d.touch(t0);
    assert_eq!(d.timeout_ms(t0 + Duration::from_micros(299_500)), 1);
    assert_eq!(d.timeout_ms(t0 + DEBOUNCE + Duration::from_secs(1)), 0);
}

#[test]
fn classify_maps_the_wait_result() {
    assert_eq!(classify(0, 3), Woken::Handle(0));
    assert_eq!(classify(2, 3), Woken::Handle(2));
    assert_eq!(classify(3, 3), Woken::Message);
    assert_eq!(classify(0x102, 3), Woken::Timeout);
    assert_eq!(classify(u32::MAX, 3), Woken::Failed);
}
