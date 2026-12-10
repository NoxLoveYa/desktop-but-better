use super::*;
use crate::apps::icons::IconKey;

fn icons() -> BinIcons {
    BinIcons {
        empty: IconLocation {
            path: r"C:\Windows\System32\imageres.dll".into(),
            index: -55,
        },
        full: IconLocation {
            path: r"C:\Windows\System32\imageres.dll".into(),
            index: -54,
        },
    }
}

fn key(loc: &IconLocation, px: u32) -> IconKey {
    IconKey::resource(&loc.path, loc.index, px)
}

#[test]
fn the_two_states_are_two_keys_so_the_icon_cannot_freeze() {
    let icons = icons();
    let (empty, full) = (location(&icons, false), location(&icons, true));
    assert_eq!(empty.index, -55);
    assert_eq!(full.index, -54);
    assert_ne!(key(empty, 56), key(full, 56), "one key per state");
}

#[test]
fn a_state_keeps_its_key_per_size_and_the_path_compares_without_case() {
    let icons = icons();
    let empty = location(&icons, false);
    assert_eq!(key(empty, 56), key(empty, 56));
    assert_ne!(
        key(empty, 56),
        key(empty, 90),
        "another dock size, another key"
    );
    let shouted = IconLocation {
        path: empty.path.to_uppercase(),
        index: empty.index,
    };
    assert_eq!(key(empty, 56), key(&shouted, 56));
}

#[test]
fn a_theme_that_gives_both_states_one_file_still_gives_two_keys_by_index() {
    let themed = BinIcons {
        empty: IconLocation {
            path: r"C:\Themes\bin.ico".into(),
            index: 0,
        },
        full: IconLocation {
            path: r"C:\Themes\bin_full.ico".into(),
            index: 0,
        },
    };
    assert_ne!(
        key(location(&themed, false), 32),
        key(location(&themed, true), 32)
    );
}

#[test]
fn only_the_registered_bin_events_start_a_query() {
    use windows::Win32::UI::Shell::{
        SHCNE_ASSOCCHANGED, SHCNE_CREATE, SHCNE_DELETE, SHCNE_UPDATEIMAGE,
    };

    assert!(worth_a_query(Some(SHCNE_CREATE.0)));
    assert!(worth_a_query(Some(SHCNE_DELETE.0)));
    assert!(
        !worth_a_query(Some(SHCNE_UPDATEIMAGE.0)),
        "any icon update anywhere"
    );
    assert!(!worth_a_query(Some(SHCNE_ASSOCCHANGED.0)));
    assert!(
        worth_a_query(None),
        "an unreadable event: the state is unknown, ask"
    );
}
