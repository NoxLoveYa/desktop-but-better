use super::*;
use crate::intent::Target;
use crate::rank::rank;
use crate::usage::Usage;

fn win(title: &str, app: &str, key: Option<&str>) -> WinItem {
    WinItem {
        hwnd: 1,
        title: title.to_owned(),
        app: app.to_owned(),
        app_key: key.map(str::to_owned),
        icon: None,
        place: String::new(),
        minimized: false,
        elevated: false,
    }
}

fn app(name: &str, kind: Kind) -> Entry {
    Entry {
        key: format!("app:{}", name.to_lowercase()),
        kind,
        name: name.to_owned(),
        folded: fold(name),
        keywords: Vec::new(),
        detail: String::new(),
        launch: Target::Path(String::new()),
        admin_path: None,
    }
}

fn ranked_entries(entries: &[Entry], q: &str) -> Vec<(usize, i32)> {
    let mut out = Vec::new();
    rank(entries, &fold(q), &Usage::default(), 100, false, &mut out);
    out
}

fn ranked_wins(windows: &[WinItem], q: &str) -> Vec<(usize, i32)> {
    rank_windows(windows, &fold(q))
}

#[test]
fn titles_fold_to_their_words() {
    let f = fold_title("#general | Server - Discord");
    assert_eq!(f.text, "general server discord");
    assert_eq!(f.word_starts, [0, 8, 15]);
    assert_eq!(fold_title("  ").text, "");
    assert_eq!(
        fold_title("C:\\Users\\x.txt - Notepad").text,
        "c users x txt notepad"
    );
    // Decomposed accents survive (the producer decomposes, fold drops the marks).
    assert_eq!(fold_title("Cafe\u{301} menu").text, "cafe menu");
}

#[test]
fn a_title_word_matches_at_prefix_tier() {
    let w = [win(
        "#general | Server - Discord",
        "Discord",
        Some("app:discord"),
    )];
    let ranked = ranked_wins(&w, "general");
    assert_eq!(ranked.len(), 1);
    // Prefix tier 900 - min(50, 2 x 15 extra chars), minus the window bonus 30.
    assert_eq!(ranked[0], (0, 900 - 30 - 30));
}

#[test]
fn one_character_gives_no_windows() {
    let w = [win("Discord", "Discord", None)];
    assert!(ranked_wins(&w, "d").is_empty());
    assert!(ranked_wins(&w, " d ").is_empty());
    assert!(ranked_wins(&w, "-d-").is_empty());
    assert!(!ranked_wins(&w, "di").is_empty());
}

#[test]
fn no_fuzzy_matches() {
    let w = [win("Quarterly Budget", "Excel", None)];
    assert!(ranked_wins(&w, "qbt").is_empty());
    assert!(ranked_wins(&w, "qrtly").is_empty());
}

#[test]
fn the_app_name_matches_with_the_keyword_penalty() {
    let w = [win("Untitled", "Notepad", None)];
    assert_eq!(ranked_wins(&w, "notepad"), [(0, 1000 - 150 - 30)]);
}

#[test]
fn ties_go_to_the_more_recent_window() {
    let w = [win("Report B", "Word", None), win("Report A", "Word", None)];
    assert_eq!(ranked_wins(&w, "report"), [(0, 866), (1, 866)]);
}

#[test]
fn query_punctuation_matches_like_title_punctuation() {
    let w = [win("main.rs - Visual Studio Code", "Code", None)];
    assert!(!ranked_wins(&w, "main.rs").is_empty());
    assert!(!ranked_wins(&w, "main rs").is_empty());
}

#[test]
fn details_list_the_parts_that_apply() {
    let mut w = win("T", "Discord", None);
    assert_eq!(detail(&w), "Discord");
    w.place = "Monitor 2".to_owned();
    w.minimized = true;
    w.elevated = true;
    assert_eq!(
        detail(&w),
        "Discord \u{b7} Monitor 2 \u{b7} Minimised \u{b7} Administrator"
    );
    w.app.clear();
    w.place.clear();
    assert_eq!(detail(&w), "Minimised \u{b7} Administrator");
}

#[test]
fn key_is_the_decimal_handle() {
    assert_eq!(key(197_430), "win:197430");
}

fn discord_running() -> (Vec<Entry>, Vec<WinItem>) {
    let entries = vec![app("Discord", Kind::App), app("Notepad", Kind::App)];
    let windows = vec![
        win(
            "#general | Server - Discord",
            "Discord",
            Some("app:discord"),
        ),
        win("Untitled - Notepad", "Notepad", Some("app:notepad")),
        win("Discord Updater", "Discord", Some("app:discord")),
    ];
    (entries, windows)
}

#[test]
fn discord_not_running_the_app_is_the_top_hit() {
    let (entries, _) = discord_running();
    let ranked = ranked_entries(&entries, "discord");
    assert_eq!(ranked[0], (0, 1030));
    let top = top_hit(&ranked, &entries, &[], &[]);
    assert_eq!(top, Some(Top::Entry(0)));
}

#[test]
fn discord_running_the_latest_window_is_the_top_hit() {
    let (entries, windows) = discord_running();
    let ranked = ranked_entries(&entries, "discord");
    let wins = ranked_wins(&windows, "discord");
    // "Discord Updater" is a prefix match (900 - 16 - 30); the other title matches through the app name (1000 - 150 - 30).
    assert_eq!(wins, [(2, 854), (0, 820)]);
    let top = top_hit(&ranked, &entries, &windows, &wins);
    assert_eq!(
        top,
        Some(Top::Window {
            index: 0,
            via_app: true
        })
    );
    // The other window shows in the section; the top-hit window does not repeat.
    assert_eq!(section(&wins, top), [2]);
}

#[test]
fn a_title_hit_with_no_matching_app_is_a_window_top_hit() {
    let (entries, windows) = discord_running();
    let ranked = ranked_entries(&entries, "general");
    assert!(ranked.is_empty());
    let wins = ranked_wins(&windows, "general");
    let top = top_hit(&ranked, &entries, &windows, &wins);
    assert_eq!(
        top,
        Some(Top::Window {
            index: 0,
            via_app: false
        })
    );
    assert!(section(&wins, top).is_empty());
}

#[test]
fn a_tie_goes_to_the_catalog_and_a_higher_window_wins() {
    let entries = vec![app("Display", Kind::Setting)];
    let windows = vec![win("Display", "Settings", None)];
    assert_eq!(
        top_hit(&[(0, 820)], &entries, &windows, &[(0, 820)]),
        Some(Top::Entry(0))
    );
    assert_eq!(
        top_hit(&[(0, 820)], &entries, &windows, &[(0, 821)]),
        Some(Top::Window {
            index: 0,
            via_app: false
        })
    );
}

#[test]
fn nothing_below_500_is_a_top_hit() {
    let entries = vec![app("Display", Kind::Setting)];
    let windows = vec![win("Display", "Settings", None)];
    assert_eq!(top_hit(&[(0, 499)], &entries, &windows, &[(0, 300)]), None);
    assert_eq!(top_hit(&[], &entries, &windows, &[(0, 499)]), None);
    assert_eq!(top_hit(&[], &entries, &windows, &[]), None);
}

#[test]
fn a_non_app_top_hit_stays_even_with_windows_of_its_key() {
    let mut setting = app("Display", Kind::Setting);
    setting.key = "set:display".to_owned();
    let windows = vec![win("Display", "Settings", Some("set:display"))];
    assert_eq!(
        top_hit(&[(0, 900)], &[setting], &windows, &[]),
        Some(Top::Entry(0))
    );
}

#[test]
fn the_section_holds_four_rows() {
    let entries = vec![app("Chrome", Kind::App)];
    let windows: Vec<WinItem> = (0..6)
        .map(|i| win(&format!("Tab {i}"), "Chrome", Some("app:chrome")))
        .collect();
    let ranked = ranked_entries(&entries, "chrome");
    let wins = ranked_wins(&windows, "chrome");
    assert_eq!(wins.len(), 6);
    let top = top_hit(&ranked, &entries, &windows, &wins);
    assert_eq!(
        top,
        Some(Top::Window {
            index: 0,
            via_app: true
        })
    );
    assert_eq!(section(&wins, top), [1, 2, 3, 4]);
    // Without a top-hit window the first four show.
    assert_eq!(section(&wins, Some(Top::Entry(0))), [0, 1, 2, 3]);
    assert_eq!(section(&wins, None), [0, 1, 2, 3]);
}

#[test]
fn windows_apply_from_two_characters_that_are_not_separators() {
    assert!(!applies(&fold("d")));
    assert!(!applies(&fold(" d ")));
    assert!(applies(&fold("di")));
    assert!(
        !applies(&fold("#g")),
        "punctuation is spacing, like in a title"
    );
    assert!(applies(&fold("g#h")));
    assert!(!applies(&fold("")));
}
