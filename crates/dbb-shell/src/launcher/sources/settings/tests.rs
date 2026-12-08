use super::*;

fn page(uri: &str, title: &str, keywords: &[&str]) -> RawPage {
    RawPage {
        uri: uri.into(),
        title: title.into(),
        keywords: keywords.iter().map(|k| (*k).into()).collect(),
    }
}

/// A fake resolver: `@t:<text>` resolves to `<text>`, everything else does not.
fn resolve(s: &str) -> Option<String> {
    s.strip_prefix("@t:").map(str::to_owned)
}

#[test]
fn a_multi_reference_string_is_split_before_it_is_resolved() {
    assert_eq!(
        split_refs("@@a.dll,-1@b.dll,-2"),
        vec!["@a.dll,-1", "@b.dll,-2"]
    );
    assert_eq!(
        split_refs("@{windows?ms-resource://x/y}@{windows?ms-resource://x/z}"),
        vec![
            "@{windows?ms-resource://x/y}",
            "@{windows?ms-resource://x/z}"
        ]
    );
    assert_eq!(split_refs("  plain words "), vec!["plain words"]);
    assert_eq!(split_refs(""), Vec::<&str>::new());
    assert_eq!(split_refs("@"), Vec::<&str>::new());
}

#[test]
fn a_known_page_gets_its_resolved_title_and_keywords() {
    let mut out = RawWords::new();
    let pages = [page(
        "SettingsPagePowerAndBattery",
        "@t:Battery saver",
        &["@t:charge;power plan", "@t:energy"],
    )];
    collect(&mut out, &pages, &resolve);
    assert_eq!(
        out["ms-settings:powersleep"],
        vec!["Battery saver", "charge", "power plan", "energy"]
    );
}

#[test]
fn a_page_without_a_known_match_adds_nothing() {
    let mut out = RawWords::new();
    let pages = [
        page("SettingsPageNoSuchThing", "@t:x", &["@t:y"]),
        page(
            r"%windir%\system32\rundll32.exe shell32.dll,Control_RunDLL inetcpl.cpl,,0",
            "@t:Internet",
            &[],
        ),
    ];
    collect(&mut out, &pages, &resolve);
    assert!(out.is_empty());
}

#[test]
fn unresolved_strings_are_skipped_and_words_are_deduplicated() {
    let mut out = RawWords::new();
    let pages = [
        page(
            "SettingsPageAbout",
            "@t:Specs",
            &["@nothing,-1", "@t:specs;Version"],
        ),
        page("Microsoft.System", "@t:version", &[]),
    ];
    collect(&mut out, &pages, &resolve);
    assert_eq!(out["ms-settings:about"], vec!["Specs", "Version"]);
}

#[test]
fn over_long_words_and_the_per_page_cap_hold() {
    let long = "x".repeat(MAX_WORD_CHARS + 1);
    let many: Vec<String> = (0..MAX_WORDS_PER_PAGE + 10)
        .map(|i| format!("@t:w{i}"))
        .collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let mut out = RawWords::new();
    let pages = [
        page("SettingsPageAbout", &format!("@t:{long}"), &many),
        page("Microsoft.System", "@t:late", &[]),
    ];
    collect(&mut out, &pages, &resolve);
    let words = &out["ms-settings:about"];
    assert_eq!(words.len(), MAX_WORDS_PER_PAGE);
    assert!(words.iter().all(|w| w.chars().count() <= MAX_WORD_CHARS));
    assert!(!words.contains(&"late".to_owned()));
}

#[test]
fn a_full_page_is_not_resolved_any_further() {
    let calls = std::cell::Cell::new(0usize);
    let counting = |s: &str| {
        calls.set(calls.get() + 1);
        resolve(s)
    };
    let many: Vec<String> = (0..MAX_WORDS_PER_PAGE + 20)
        .map(|i| format!("@t:w{i}"))
        .collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let mut out = RawWords::new();
    collect(
        &mut out,
        &[page("SettingsPageAbout", "@t:t", &many)],
        &counting,
    );
    assert_eq!(calls.get(), MAX_WORDS_PER_PAGE);
}

#[test]
fn the_words_are_folded_on_the_worker_and_empty_ones_go() {
    let mut raw = RawWords::new();
    raw.insert(
        "ms-settings:about",
        vec!["Power Plan".into(), String::new(), "VSCode".into()],
    );
    let folded = fold_words(raw, &dbb_launcher::fold::fold);
    let about = &folded["ms-settings:about"];
    assert_eq!(about.len(), 2);
    assert_eq!(about[0].text, "power plan");
    assert_eq!(about[1].text, "vscode");
    assert_eq!(about[1].word_starts, vec![0, 2]);
}

/// Reads this PC's Settings index files for real and prints what the match table made of them (read only: no window,
/// no launch; `SHLoadIndirectString` loads resource modules from `%WINDIR%`).
/// Run: `cargo test -p dbb-shell launcher::sources::settings -- --ignored --nocapture`.
#[test]
#[ignore = "reads the system's Settings index files"]
fn live_the_match_table_against_this_pcs_index() {
    let started = std::time::Instant::now();
    let words = load();
    let total: usize = words.values().map(Vec::len).sum();
    println!(
        "settings words: {} of {} built-in pages got words, {total} words, {} ms",
        words.len(),
        dbb_launcher::settings_fallback::pages().len(),
        started.elapsed().as_millis()
    );
    assert!(words.keys().all(|uri| uri.starts_with("ms-settings:")));
    assert!(words.values().all(|w| w.len() <= MAX_WORDS_PER_PAGE));
}
