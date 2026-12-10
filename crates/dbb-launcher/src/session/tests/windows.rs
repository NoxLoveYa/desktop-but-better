//! Open windows in the search (`docs/launcher-extras.md` §2): rows, the top-hit rule, Enter, Shift+Enter, Ctrl+W, the
//! menu, late lists and the two settings.

use super::*;
use crate::catalog::WinItem;
use crate::view::{Note, Section};

pub(super) fn win(hwnd: i64, title: &str, app: &str, key: Option<&str>) -> WinItem {
    WinItem {
        hwnd,
        title: title.to_owned(),
        app: app.to_owned(),
        app_key: key.map(str::to_owned),
        icon: Some(Target::Path(format!("C:\\{app}.exe"))),
        place: String::new(),
        minimized: false,
        elevated: false,
    }
}

fn discord_windows() -> Vec<WinItem> {
    vec![
        win(11, "#general - Discord", "Discord", Some("app:discord")),
        win(12, "#random - Discord", "Discord", Some("app:discord")),
    ]
}

fn discord_session(running: bool) -> Session {
    let mut entries = base_entries();
    entries.push(app(
        "app:discord",
        "Discord",
        Some("C:\\Discord\\Discord.exe"),
    ));
    let mut s = session_with(entries, cmd_facts());
    if running {
        s.set_windows(discord_windows());
    }
    s
}

fn row_keys(s: &Session) -> Vec<(Section, &str)> {
    s.view()
        .rows
        .iter()
        .map(|r| (r.section, r.key.as_str()))
        .collect()
}

#[test]
fn discord_running_gives_its_latest_window_first_and_the_app_stays_in_apps() {
    let mut s = discord_session(true);
    type_text(&mut s, "discord");
    assert_eq!(
        row_keys(&s),
        [
            (Section::TopHit, "win:11"),
            (Section::Apps, "app:discord"),
            (Section::Windows, "win:12"),
        ]
    );
    assert_eq!(s.view().focus, Some(Focus::Row(0)));
    let o = press(&mut s, VK_RETURN);
    assert_eq!(
        o.intents,
        vec![
            Intent::Picked {
                query: "discord".to_owned(),
                key: "app:discord".to_owned()
            },
            Intent::Switch { hwnd: 11 },
        ],
        "the pick goes under the app's key, never the window's"
    );
    assert!(o.close);
}

#[test]
fn discord_not_running_is_the_app_and_enter_starts_it() {
    let mut s = discord_session(false);
    type_text(&mut s, "discord");
    assert_eq!(row_keys(&s), [(Section::TopHit, "app:discord")]);
    let o = press(&mut s, VK_RETURN);
    assert_eq!(o.intents.len(), 2);
    assert!(matches!(&o.intents[1], Intent::Open { key, .. } if key == "app:discord"));
    assert!(o.close);
}

#[test]
fn the_app_row_in_apps_still_starts_the_app() {
    let mut s = discord_session(true);
    type_text(&mut s, "discord");
    s.hover(Some(Focus::Row(1)));
    let o = press(&mut s, VK_RETURN);
    assert!(
        matches!(&o.intents[..], [Intent::Picked { .. }, Intent::Open { key, .. }] if key == "app:discord")
    );
}

#[test]
fn a_title_match_is_the_top_hit_and_records_nothing() {
    let mut s = discord_session(true);
    type_text(&mut s, "general");
    assert_eq!(row_keys(&s), [(Section::TopHit, "win:11")]);
    let o = press(&mut s, VK_RETURN);
    assert_eq!(o.intents, vec![Intent::Switch { hwnd: 11 }]);
    assert!(o.close);
}

#[test]
fn history_off_records_no_pick_for_the_window_either() {
    let mut s = session_with(
        {
            let mut e = base_entries();
            e.push(app("app:discord", "Discord", None));
            e
        },
        Facts {
            history: false,
            ..cmd_facts()
        },
    );
    s.set_windows(discord_windows());
    type_text(&mut s, "discord");
    assert_eq!(
        press(&mut s, VK_RETURN).intents,
        vec![Intent::Switch { hwnd: 11 }]
    );
}

#[test]
fn one_character_stays_an_app_search() {
    let mut s = discord_session(true);
    type_text(&mut s, "d");
    assert!(s.view().rows.iter().all(|r| r.kind != Kind::Window));
}

#[test]
fn shift_enter_starts_a_new_window_of_the_app() {
    let mut s = discord_session(true);
    type_text(&mut s, "discord");
    let o = s.key(VK_RETURN, false, true, false, T0);
    assert!(
        matches!(&o.intents[..], [Intent::Picked { .. }, Intent::Open { key, .. }] if key == "app:discord")
    );
    assert!(o.close);
    // A window whose app is not in the catalog has nothing to start.
    let mut s = cmd_session();
    s.set_windows(vec![win(5, "Untitled - Mystery", "Mystery", None)]);
    type_text(&mut s, "mystery");
    let o = s.key(VK_RETURN, false, true, false, T0);
    assert!(o.intents.is_empty() && !o.close);
}

#[test]
fn ctrl_w_closes_the_window_and_the_panel_stays_open() {
    let mut s = discord_session(true);
    type_text(&mut s, "general");
    let o = s.key(VK_W, true, false, false, T0);
    assert_eq!(o.intents, vec![Intent::CloseWindow { hwnd: 11 }]);
    assert!(!o.close);
    // Without Ctrl, W is just not a key of ours.
    assert!(s.key(VK_W, false, false, false, T0).intents.is_empty());
}

#[test]
fn ctrl_w_on_an_elevated_window_gives_the_note_and_no_intent() {
    let mut s = cmd_session();
    let mut admin = win(7, "Task Manager", "Task Manager", None);
    admin.elevated = true;
    s.set_windows(vec![admin]);
    type_text(&mut s, "task manager");
    let o = s.key(VK_W, true, false, false, T0);
    assert!(o.intents.is_empty() && !o.close);
    assert_eq!(s.view().note, Some(Note::NeedsAdmin));
    assert!(s.view().rows[0].detail.ends_with("Administrator"));
    press(&mut s, VK_DOWN);
    assert_eq!(s.view().note, None, "the next key clears it");
}

#[test]
fn ctrl_enter_on_a_window_does_nothing() {
    let mut s = discord_session(true);
    type_text(&mut s, "general");
    for shift in [false, true] {
        let o = s.key(VK_RETURN, true, shift, false, T0);
        assert!(o.intents.is_empty() && !o.close);
    }
}

#[test]
fn a_late_window_list_keeps_the_selection_on_its_row() {
    let mut s = cmd_session();
    let three = |first: i64| {
        (first..first + 3)
            .map(|h| win(h, &format!("Report {h}"), "Word", None))
            .collect::<Vec<_>>()
    };
    s.set_windows(three(1));
    type_text(&mut s, "report");
    let at = s.view().rows.iter().position(|r| r.key == "win:3").unwrap();
    s.hover(Some(Focus::Row(at)));
    let o = s.set_windows([vec![win(9, "Report 9", "Word", None)], three(1)].concat());
    assert!(o.redraw);
    let now = s.view().rows.iter().position(|r| r.key == "win:3").unwrap();
    assert_eq!(s.view().focus, Some(Focus::Row(now)), "stays on win:3");
    assert!(
        s.set_windows([vec![win(9, "Report 9", "Word", None)], three(1)].concat())
            == Outcome::default(),
        "an equal list changes nothing"
    );
}

#[test]
fn a_vanished_selected_window_moves_the_selection_to_a_row_that_exists() {
    let mut s = cmd_session();
    let list: Vec<WinItem> = (1..=5)
        .map(|h| win(h, &format!("Report {h}"), "Word", None))
        .collect();
    s.set_windows(list.clone());
    type_text(&mut s, "report");
    s.hover(Some(Focus::Row(4)));
    assert_eq!(s.view().rows[4].key, "win:5");
    s.set_windows(list[..2].to_vec());
    assert_eq!(s.view().rows.len(), 2);
    assert_eq!(s.view().focus, Some(Focus::Row(1)));
}

#[test]
fn window_search_off_gives_no_section_and_no_top_hit_rule() {
    let mut e = base_entries();
    e.push(app("app:discord", "Discord", None));
    let mut s = session_with(
        e,
        Facts {
            windows: false,
            ..cmd_facts()
        },
    );
    s.set_windows(discord_windows());
    type_text(&mut s, "discord");
    assert_eq!(row_keys(&s), [(Section::TopHit, "app:discord")]);
    let o = s.set_facts(cmd_facts());
    assert!(o.redraw);
    assert_eq!(
        s.view().rows[0].key,
        "win:11",
        "turning it on brings it back"
    );
}

#[test]
fn the_window_menu_has_switch_close_and_a_new_window() {
    let mut s = discord_session(true);
    type_text(&mut s, "general");
    press(&mut s, VK_APPS);
    let labels = |s: &Session| -> Vec<(String, bool)> {
        let m = s.view().menu.as_ref().unwrap();
        m.items
            .iter()
            .map(|i| (i.label.clone(), i.enabled))
            .collect()
    };
    assert_eq!(
        labels(&s),
        [
            ("Switch to".to_owned(), true),
            ("Close window".to_owned(), true),
            ("Open a new window".to_owned(), true),
        ]
    );
    press(&mut s, VK_DOWN);
    let o = press(&mut s, VK_RETURN);
    assert_eq!(o.intents, vec![Intent::CloseWindow { hwnd: 11 }]);
    assert!(!o.close, "closing keeps the panel open");
    // An elevated window cannot be closed from here.
    let mut s = cmd_session();
    let mut admin = win(7, "Task Manager", "Task Manager", None);
    admin.elevated = true;
    s.set_windows(vec![admin]);
    type_text(&mut s, "task manager");
    press(&mut s, VK_APPS);
    assert_eq!(
        labels(&s),
        [
            ("Switch to".to_owned(), true),
            ("Close window (needs administrator)".to_owned(), false),
        ]
    );
}
