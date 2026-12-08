//! Places (Recycle Bin, This PC, the user's folders): found by their names and English words, opened like an item, and
//! never pinnable, never run as administrator, never located.

use super::*;
use crate::view::Section;

/// A place entry as the shell side builds it: the shell's name, the English words, a launch target.
fn place(id: &str, name: &str, words: &[&str], system: bool, open: &str) -> Entry {
    let mut e = entry(
        &format!("place:{id}"),
        Kind::Place,
        name,
        words,
        Target::Path(open.to_owned()),
        None,
    );
    e.detail = if system { "System" } else { "Folder" }.to_owned();
    e
}

fn session_of(extra: Vec<Entry>) -> Session {
    let mut entries = base_entries();
    entries.extend(extra);
    session_with(entries, facts())
}

fn english_places() -> Vec<Entry> {
    vec![
        // The Settings page the owner saw instead of the Recycle Bin: it has the words as a keyword.
        entry(
            "set:storage",
            Kind::Setting,
            "Storage",
            &["recycle bin", "disk"],
            Target::Uri("ms-settings:storagesense".to_owned()),
            None,
        ),
        place(
            "recycle-bin",
            "Recycle Bin",
            &["recycle bin", "trash", "bin", "trash can"],
            true,
            "shell:RecycleBinFolder",
        ),
        // A French shell: the name is localized, the English words stay.
        place(
            "this-pc",
            "Ce PC",
            &["this pc", "my computer", "computer"],
            true,
            "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
        ),
        place(
            "downloads",
            "Downloads",
            &["download"],
            false,
            r"C:\Users\Ada\Downloads",
        ),
    ]
}

fn with_places() -> Session {
    session_of(english_places())
}
fn top_key(s: &Session) -> (&str, Section) {
    let row = &s.view().rows[0];
    (row.key.as_str(), row.section)
}

#[test]
fn a_place_is_the_top_hit_for_its_name_and_its_english_words() {
    for (query, key) in [
        ("recycle bin", "place:recycle-bin"),
        ("trash", "place:recycle-bin"),
        ("bin", "place:recycle-bin"),
        ("downloads", "place:downloads"),
        ("download", "place:downloads"),
        ("my computer", "place:this-pc"),
        ("ce pc", "place:this-pc"),
    ] {
        let mut s = with_places();
        type_text(&mut s, query);
        let v = s.view();
        assert_eq!(
            top_key(&s),
            (key, Section::TopHit),
            "{query}: {:?}",
            keys(v)
        );
        let row = &v.rows[0];
        assert_eq!(row.kind, Kind::Place);
        assert!(
            row.icon.is_some(),
            "{query}: the icon comes from the launch target"
        );
    }
}

#[test]
fn a_place_is_found_by_its_shell_name_in_another_language() {
    for query in ["corbeille", "trash", "recycle bin"] {
        let mut s = session_of(vec![place(
            "recycle-bin",
            "Corbeille",
            &["recycle bin", "trash"],
            true,
            "shell:RecycleBinFolder",
        )]);
        type_text(&mut s, query);
        assert_eq!(
            top_key(&s),
            ("place:recycle-bin", Section::TopHit),
            "{query}"
        );
    }
}

#[test]
fn network_finds_the_settings_page_because_there_is_no_network_place() {
    let mut extra = english_places();
    extra.push(entry(
        "set:network",
        Kind::Setting,
        "Network & internet",
        &["network"],
        Target::Uri("ms-settings:network".to_owned()),
        None,
    ));
    let mut s = session_of(extra);
    type_text(&mut s, "network");
    assert_eq!(
        top_key(&s),
        ("set:network", Section::TopHit),
        "{:?}",
        keys(s.view())
    );
}

#[test]
fn places_have_their_own_section_after_the_apps() {
    let mut extra = english_places();
    extra.push(app("app:dm", "Download Manager", None));
    extra.push(app("app:dh", "Download Helper", None));
    let mut s = session_of(extra);
    type_text(&mut s, "download");
    let sections: Vec<Section> = s.view().rows.iter().map(|r| r.section).collect();
    assert_eq!(
        sections,
        [Section::TopHit, Section::Apps, Section::Places],
        "{:?}",
        keys(s.view())
    );
}
#[test]
fn enter_on_a_place_opens_its_target_and_records_the_pick() {
    let mut s = with_places();
    type_text(&mut s, "downloads");
    let o = press_at(&mut s, VK_RETURN, T0 + 1000);
    assert_eq!(
        o.intents,
        vec![
            Intent::Picked {
                query: "downloads".to_owned(),
                key: "place:downloads".to_owned()
            },
            Intent::Open {
                key: "place:downloads".to_owned(),
                launch: Target::Path(r"C:\Users\Ada\Downloads".to_owned())
            },
        ]
    );
    assert!(o.close);
}

#[test]
fn a_place_menu_has_open_only_so_nothing_to_pin_or_run_as_administrator() {
    let mut s = with_places();
    type_text(&mut s, "recycle bin");
    s.click(Focus::Row(0), true, T0);
    let menu = s.view().menu.clone().expect("menu");
    let labels: Vec<&str> = menu.items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(labels, ["Open"]);
    assert!(menu.items.iter().all(|i| !matches!(
        i.intent,
        Intent::SetPin { .. } | Intent::RunAsAdmin { .. } | Intent::Locate { .. }
    )));
}

#[test]
fn a_place_has_no_administrator_and_no_locate_row() {
    for query in ["recycle bin", "downloads", "ce pc"] {
        let mut s = with_places();
        type_text(&mut s, query);
        assert!(
            s.key(VK_RETURN, true, true, false, T0).intents.is_empty(),
            "{query}: Ctrl+Shift+Enter"
        );
        assert!(
            s.key(VK_RETURN, true, false, false, T0).intents.is_empty(),
            "{query}: Ctrl+Enter"
        );
    }
}
