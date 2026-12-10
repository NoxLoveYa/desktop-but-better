use windows::Win32::{
    Foundation::{LPARAM, WPARAM},
    UI::Shell::{
        FILEOPERATION_FLAGS, FOFX_ADDUNDORECORD, FOFX_RECYCLEONDELETE, FOF_ALLOWUNDO,
        FOF_NOCONFIRMATION, FOF_WANTNUKEWARNING, SHCNE_ALLEVENTS, SHCNE_ASSOCCHANGED, SHCNE_CREATE,
        SHCNE_DELETE, SHCNE_UPDATEDIR, SHCNE_UPDATEIMAGE,
    },
};

use super::icon::{expand_env, resolve};
use super::notify::event_mask;
use super::ops::no_confirm_recycle;
use super::*;

fn has(flags: FILEOPERATION_FLAGS, flag: FILEOPERATION_FLAGS) -> bool {
    flags.0 & flag.0 == flag.0
}

#[test]
fn op_flags_always_recycle_with_undo() {
    for no_confirm in [false, true] {
        let flags = op_flags(no_confirm);
        assert!(has(flags, FOFX_RECYCLEONDELETE), "no_confirm {no_confirm}");
        assert!(has(flags, FOF_ALLOWUNDO), "no_confirm {no_confirm}");
        assert!(has(flags, FOFX_ADDUNDORECORD), "no_confirm {no_confirm}");
    }
}

#[test]
fn op_flags_never_skip_confirmation_without_the_nuke_warning() {
    for no_confirm in [false, true] {
        let flags = op_flags(no_confirm);
        if has(flags, FOF_NOCONFIRMATION) {
            assert!(has(flags, FOF_WANTNUKEWARNING), "no_confirm {no_confirm}");
        }
        assert!(has(flags, FOF_WANTNUKEWARNING), "no_confirm {no_confirm}");
    }
}

#[test]
fn op_flags_drop_only_the_prompt_when_confirmation_is_off() {
    assert!(!has(op_flags(false), FOF_NOCONFIRMATION));
    assert!(has(op_flags(true), FOF_NOCONFIRMATION));
    assert_eq!(op_flags(true).0 & !FOF_NOCONFIRMATION.0, op_flags(false).0);
}

#[test]
fn confirmation_setting_is_bit_two() {
    assert!(no_confirm_recycle(0b100));
    assert!(no_confirm_recycle(0b1111_1111));
    assert!(!no_confirm_recycle(0b011));
    assert!(!no_confirm_recycle(0));
}

#[test]
fn recycle_of_nothing_is_done_without_com() {
    assert_eq!(recycle(None, &[]), Ok(RecycleOutcome::Done));
}

#[test]
fn query_reads_the_bin_without_changing_it() {
    let state = query().expect("SHQueryRecycleBinW");
    assert!(state.items >= 0 && state.bytes >= 0, "{state:?}");
    assert_eq!(state.is_full(), state.items > 0);
}

#[test]
fn bin_state_icon_choice() {
    assert!(!BinState::default().is_full());
    assert!(BinState { items: 1, bytes: 0 }.is_full());
}

#[test]
fn event_mask_covers_the_bin_events_only() {
    let mask = event_mask() as u32;
    for e in [SHCNE_CREATE, SHCNE_DELETE] {
        assert_eq!(mask & e.0, e.0);
    }
    assert_eq!(mask & SHCNE_ASSOCCHANGED.0, 0);
    assert_ne!(mask, SHCNE_ALLEVENTS.0);
}

#[test]
fn the_global_icon_update_is_not_a_bin_event() {
    assert_eq!(event_mask() as u32 & SHCNE_UPDATEIMAGE.0, 0);
    assert!(!is_bin_event(SHCNE_UPDATEIMAGE.0));
    assert!(!is_bin_event(SHCNE_ASSOCCHANGED.0));
    assert!(!is_bin_event(0));
}

#[test]
fn the_registered_events_are_bin_events() {
    for e in [SHCNE_CREATE, SHCNE_DELETE, SHCNE_UPDATEDIR] {
        assert!(is_bin_event(e.0), "{e:?}");
    }
}

#[test]
fn a_bad_notification_handle_gives_no_event() {
    assert_eq!(notification_event(WPARAM(0), LPARAM(0)), None);
}

fn loc(path: &str, index: i32) -> IconLocation {
    IconLocation {
        path: path.into(),
        index,
    }
}

#[test]
fn parse_location_shapes() {
    assert_eq!(parse_location(r"C:\a\b.dll,3"), Some(loc(r"C:\a\b.dll", 3)));
    assert_eq!(
        parse_location(r"C:\a\b.dll,-55"),
        Some(loc(r"C:\a\b.dll", -55))
    );
    assert_eq!(
        parse_location(r#""C:\a b\c.dll",7"#),
        Some(loc(r"C:\a b\c.dll", 7))
    );
    assert_eq!(
        parse_location(r#""C:\a b\c.dll,7""#),
        Some(loc(r"C:\a b\c.dll", 7))
    );
    assert_eq!(
        parse_location(r"  C:\a\b.ico  "),
        Some(loc(r"C:\a\b.ico", 0))
    );
    assert_eq!(
        parse_location(r"C:\a\b.dll, 4 "),
        Some(loc(r"C:\a\b.dll", 4))
    );
}

#[test]
fn parse_location_keeps_a_comma_that_is_not_an_index() {
    assert_eq!(
        parse_location(r"C:\a,b\c.ico"),
        Some(loc(r"C:\a,b\c.ico", 0))
    );
}

#[test]
fn parse_location_rejects_empty_paths() {
    assert_eq!(parse_location(""), None);
    assert_eq!(parse_location("   "), None);
    assert_eq!(parse_location(",3"), None);
    assert_eq!(parse_location(r#""",3"#), None);
}

#[test]
fn expand_env_cases() {
    let lookup = |name: &str| (name == "SystemRoot").then(|| r"C:\Windows".to_string());
    assert_eq!(
        expand_env(r"%SystemRoot%\System32\x.dll", lookup),
        r"C:\Windows\System32\x.dll"
    );
    assert_eq!(expand_env(r"%Nope%\x.dll", lookup), r"%Nope%\x.dll");
    assert_eq!(expand_env("100%", lookup), "100%");
    assert_eq!(expand_env("%%", lookup), "%%");
    assert_eq!(expand_env("plain", lookup), "plain");
}

#[test]
fn resolve_takes_the_first_existing_source() {
    let exists = |p: &str| p != r"C:\gone.dll";
    let fallback = ("fallback.dll", -55);
    let both = [
        Some(r"C:\user.dll,2".to_string()),
        Some(r"C:\class.dll,5".to_string()),
    ];
    assert_eq!(resolve(both, fallback, exists), loc(r"C:\user.dll", 2));
    let user_gone = [
        Some(r"C:\gone.dll,2".to_string()),
        Some(r"C:\class.dll,5".to_string()),
    ];
    assert_eq!(
        resolve(user_gone, fallback, exists),
        loc(r"C:\class.dll", 5)
    );
    let user_bad = [Some(",".to_string()), Some(r"C:\class.dll,5".to_string())];
    assert_eq!(resolve(user_bad, fallback, exists), loc(r"C:\class.dll", 5));
}

#[test]
fn resolve_falls_back_when_nothing_exists() {
    let fallback = ("fallback.dll", -54);
    assert_eq!(
        resolve([None, None], fallback, |_| true),
        loc("fallback.dll", -54)
    );
    let gone = [Some(r"C:\a.dll,1".to_string()), None];
    assert_eq!(resolve(gone, fallback, |_| false), loc("fallback.dll", -54));
}

#[test]
fn default_icons_resolve_on_this_pc() {
    let icons = default_icons();
    assert!(!icons.empty.path.is_empty() && !icons.full.path.is_empty());
    assert!(!icons.empty.path.contains('%') && !icons.full.path.contains('%'));
}

#[test]
fn paths_inside_a_bin_folder_are_recognised() {
    use std::path::Path;

    assert!(is_in_bin(Path::new(
        r"C:\$Recycle.Bin\S-1-5-21-1\$R1A2B.txt"
    )));
    assert!(is_in_bin(Path::new(r"D:\$RECYCLE.BIN\S-1-5-21-1")));
    assert!(is_in_bin(Path::new(
        r"\\?\C:\$Recycle.Bin\S-1-5-21-1\$I1A2B.txt"
    )));
    assert!(!is_in_bin(Path::new(r"C:\Users\me\Downloads\a.txt")));
    assert!(!is_in_bin(Path::new(r"C:\Users\me\$Recycle.Bin.txt")));
    assert!(!is_in_bin(Path::new(r"C:\Users\me\x$Recycle.Bin\a.txt")));
}
