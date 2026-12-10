//! The pure rows of "In use" and the view they make.

use super::*;
use crate::popover::microphone::users::{position_of, rows_of, IGNORED_TAG};

fn named(u: &MicUser) -> String {
    format!("App {}", u.group)
}

#[test]
fn one_row_per_app_even_when_it_captures_on_two_inputs() {
    let mut other = user("discord", false);
    other.device_id = "id-Webcam".into();
    let state = MicState {
        users: vec![user("discord", false), other, user("obs", false)],
        ..MicState::default()
    };
    let rows = rows_of(&state, named);
    assert_eq!(
        rows.iter().map(|r| r.group.as_str()).collect::<Vec<_>>(),
        ["discord", "obs"]
    );
    assert_eq!(rows[0].name, "App discord");
    assert_eq!(position_of(&rows, "obs"), Some(1));
    assert_eq!(position_of(&rows, "zoom"), None);
}

#[test]
fn a_row_knows_what_its_icon_and_its_button_need() {
    let packaged = MicUser {
        image: None,
        aumid: Some("Microsoft.Teams_8wekyb3d8bbwe!App".into()),
        ..user("teams", false)
    };
    let bare = MicUser {
        image: Some("  ".into()),
        aumid: None,
        ..user("pid", false)
    };
    let state = MicState {
        users: vec![user("obs", false), packaged, bare],
        ..MicState::default()
    };
    let rows = rows_of(&state, named);
    assert_eq!(
        rows[0].icon.as_ref().unwrap().path.as_deref(),
        Some(r"c:\apps\obs.exe")
    );
    assert!(rows[0].can_ignore());
    // A packaged app with no image path is drawn from its AUMID, and has nothing to put on the list.
    assert!(rows[1].icon.as_ref().unwrap().aumid.is_some());
    assert!(!rows[1].can_ignore());
    // Nothing known of it: no icon (a disc stands in), no button.
    assert!(rows[2].icon.is_none() && !rows[2].can_ignore());
    assert_eq!(rows[2].image, None);
}

#[test]
fn an_ignored_app_is_tagged() {
    let state = MicState {
        users: vec![user("obs", false), user("nvcontainer", true)],
        ..MicState::default()
    };
    let rows = rows_of(&state, named);
    assert_eq!(rows[0].tag(), None);
    assert_eq!(rows[1].tag(), Some(IGNORED_TAG));
}

#[test]
fn the_view_shows_at_most_six_apps_and_the_widths_follow_the_text() {
    system(0.8, false, &DEFAULTS);
    users((0..9).map(|i| user(&format!("app{i}"), false)).collect());
    let m = open();
    assert_eq!(m.view.users.len(), slots::MAX_USERS);
    assert_eq!(m.users.len(), 9, "all are kept");
    let w = view::widths_of(&m.view, fixed_measure, 96);
    assert!(w.percent > 0 && w.users > 0 && w.action > 0 && w.current > 0);
    // "100%" is the widest level text.
    assert_eq!(w.percent, fixed_measure("100%", &style::styles(96).label).0);
}

#[test]
fn a_current_input_is_named_by_its_row_and_none_gives_a_note() {
    system(0.8, false, &DEFAULTS);
    let m = open();
    assert_eq!(m.view.current.as_ref().unwrap().main, "Headset");
    edit_system(|s| s.devices.iter_mut().for_each(|d| d.is_default = false));
    let none = open();
    assert!(none.view.current.is_none());
    assert!(!none.view.expanded);
}

#[test]
fn the_failure_row_names_an_input_or_says_input_when_the_name_is_gone() {
    assert_eq!(
        failed_text(Some("Webcam")),
        "Couldn't switch to Webcam. Sound settings…"
    );
    assert_eq!(
        failed_text(None),
        "Couldn't switch the input. Sound settings…"
    );
}

#[test]
fn the_slots_of_the_window_do_not_overlap() {
    // The window's slots of the quads, images and texts must not overlap: a row that goes leaves its own slot to clear.
    use slots::*;
    let quads = [
        QUAD_PLATE,
        QUAD_TRACK,
        QUAD_FILL,
        QUAD_THUMB,
        QUAD_MUTE,
        QUAD_SEP,
        QUAD_SEP + MAX_SEPARATORS - 1,
        QUAD_CHEVRON,
        QUAD_CURRENT,
        QUAD_LIST_GLYPH,
        QUAD_LIST_GLYPH + MAX_LIST - 1,
        QUAD_LIST_BTN,
        QUAD_LIST_BTN + MAX_LIST - 1,
        QUAD_USER_ICON,
        QUAD_USER_ICON + MAX_USERS - 1,
        QUAD_USER_BTN,
        QUAD_USER_BTN + MAX_USERS - 1,
    ];
    for (i, a) in quads.iter().enumerate() {
        assert!(quads[i + 1..].iter().all(|b| a != b), "quad {a}");
    }
    const {
        assert!(QUAD_LIST_GLYPH + MAX_LIST <= QUAD_LIST_BTN);
        assert!(QUAD_LIST_BTN + MAX_LIST <= QUAD_USER_ICON);
        assert!(QUAD_USER_ICON + MAX_USERS <= QUAD_USER_BTN);
        assert!(TEXT_LIST + 2 * MAX_LIST <= TEXT_USER_NAME);
        assert!(TEXT_USER_NAME + MAX_USERS <= TEXT_USER_DIM);
        assert!(IMAGE_GLYPH + GLYPHS.len() <= IMAGE_USER);
    }
    for (i, g) in GLYPHS.iter().enumerate() {
        assert_eq!(glyph_slot(*g), IMAGE_GLYPH + i);
    }
}
