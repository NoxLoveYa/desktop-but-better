use super::*;
use crate::actions;
use crate::fold::fold;
use crate::intent::Target;

fn entry(prefix: &str, kind: Kind, name: &str, keywords: &[&str]) -> Entry {
    Entry {
        key: format!("{prefix}:{name}"),
        kind,
        name: name.to_owned(),
        folded: fold(name),
        keywords: keywords.iter().map(|k| fold(k)).collect(),
        detail: String::new(),
        launch: Target::Path(String::new()),
        admin_path: None,
    }
}

fn app(name: &str) -> Entry {
    entry("app", Kind::App, name, &[])
}

fn run(entries: &[Entry], q: &str, usage: &Usage, updates: bool) -> Vec<(usize, i32)> {
    let mut out = vec![(99, 99)];
    rank(entries, &fold(q), usage, 100, updates, &mut out);
    out
}

fn names<'a>(entries: &'a [Entry], ranked: &[(usize, i32)]) -> Vec<&'a str> {
    ranked
        .iter()
        .map(|(i, _)| entries[*i].name.as_str())
        .collect()
}

#[test]
fn tiers_order_exact_prefix_word_initials_substring_fuzzy() {
    let e = vec![
        app("Xdemo Notepad"),            // word prefix
        app("Notepad Plus"),             // prefix
        app("Note"),                     // exact
        app("Nice Old Tool Everything"), // initials
        app("Denote"),                   // substring
        app("Nxoxtxe"),                  // fuzzy, 3 skipped
        app("N Ote Pad Extra"),          // fuzzy, 1 skipped
    ];
    let r = run(&e, "note", &Usage::default(), false);
    assert_eq!(
        names(&e, &r),
        [
            "Note",
            "Notepad Plus",
            "Xdemo Notepad",
            "Nice Old Tool Everything",
            "Denote",
            "N Ote Pad Extra",
            "Nxoxtxe"
        ]
    );
}

#[test]
fn initials_rank_between_word_prefix_and_substring() {
    let e = vec![app("Visual Studio Code"), app("Foo Vscx"), app("Advscx")];
    let r = run(&e, "vsc", &Usage::default(), false);
    assert_eq!(names(&e, &r), ["Foo Vscx", "Visual Studio Code", "Advscx"]);
}

#[test]
fn blank_query_gives_nothing_and_out_is_cleared() {
    let e = vec![app("Notepad")];
    assert!(run(&e, "", &Usage::default(), false).is_empty());
    assert!(run(&e, "   ", &Usage::default(), false).is_empty());
    assert!(run(&e, "zzz", &Usage::default(), false).is_empty());
}

#[test]
fn diacritics_match_when_given_pre_decomposed() {
    let e = vec![app("Cafe\u{301} Maker")];
    let r = run(&e, "cafe", &Usage::default(), false);
    assert_eq!(r.len(), 1);
    assert_eq!(run(&e, "cafe\u{301} m", &Usage::default(), false).len(), 1);
}

#[test]
fn camel_case_name_matches_its_words() {
    let e = vec![app("VSCode")];
    assert_eq!(run(&e, "code", &Usage::default(), false)[0].1, 800 + 30);
}

#[test]
fn keyword_match_scores_tier_minus_150() {
    let e = vec![entry("app", Kind::App, "Windows Terminal", &["wt"])];
    let e2 = vec![entry("app", Kind::App, "Calculator", &["calc"])];
    assert_eq!(
        run(&e2, "calc", &Usage::default(), false)[0].1,
        900 - 12 + 30
    );
    let e3 = vec![entry("app", Kind::App, "Zebra", &["calc"])];
    assert_eq!(
        run(&e3, "calc", &Usage::default(), false)[0].1,
        1000 - 150 + 30
    );
    // Name initials (700) lose to the keyword's exact match (850).
    assert_eq!(run(&e, "wt", &Usage::default(), false)[0].1, 850 + 30);
}

#[test]
fn the_better_of_name_and_keyword_counts() {
    // Name substring (500) vs keyword prefix (900 - 2 - 150 = 748)
    let e = vec![entry("app", Kind::App, "Xnotepad", &["notes"])];
    assert_eq!(run(&e, "note", &Usage::default(), false)[0].1, 748 + 30);
}

#[test]
fn kind_bonuses() {
    let e = vec![
        entry("app", Kind::App, "Network", &[]),
        entry("set", Kind::Setting, "Network", &[]),
        entry("cpl", Kind::ControlPanel, "Network", &[]),
        entry("act", Kind::Action, "Network", &[]),
    ];
    let r = run(&e, "network", &Usage::default(), false);
    let score = |key: &str| {
        r.iter()
            .find(|(i, _)| e[*i].key.starts_with(key))
            .unwrap()
            .1
    };
    assert_eq!(score("app"), 1030);
    assert_eq!(score("set"), 1000);
    assert_eq!(score("cpl"), 980);
    assert_eq!(score("act"), 950);
    // The Settings page wins the tie of equal names against the Control Panel item.
    assert_eq!(names(&e, &r).len(), 4);
    assert!(e[r[1].0].key.starts_with("set"));
}

#[test]
fn power_and_update_actions_only_at_tier_800_or_better() {
    let e = actions::entries();
    // "est" is a substring of Restart and a fuzzy-capable text: never shown.
    assert!(run(&e, "est", &Usage::default(), true).is_empty());
    // "rsr" would be fuzzy for Restart.
    assert!(run(&e, "rsr", &Usage::default(), true).is_empty());
    // Initials of "Shut down" ("sd") is tier 700: not shown.
    assert!(run(&e, "sd", &Usage::default(), true).is_empty());
    // Prefix, word prefix and keyword prefix are (update rows are off here).
    assert_eq!(
        names(&e, &run(&e, "rest", &Usage::default(), false)),
        ["Restart"]
    );
    assert_eq!(
        names(&e, &run(&e, "down", &Usage::default(), false)),
        ["Shut down"]
    );
    assert_eq!(
        names(&e, &run(&e, "reboot", &Usage::default(), false)),
        ["Restart"]
    );
    assert_eq!(
        names(&e, &run(&e, "power off", &Usage::default(), false)),
        ["Shut down"]
    );
    assert_eq!(
        names(&e, &run(&e, "log", &Usage::default(), false)),
        ["Sign out"]
    );
}

#[test]
fn update_actions_absent_without_pending_updates() {
    let e = actions::entries();
    assert!(run(&e, "update", &Usage::default(), false).is_empty());
    assert!(run(&e, "install updates", &Usage::default(), false).is_empty());
    assert!(run(&e, "update and restart", &Usage::default(), false).is_empty());
    // Other actions are not affected.
    assert_eq!(run(&e, "restart", &Usage::default(), false).len(), 1);
    let on = run(&e, "update", &Usage::default(), true);
    assert_eq!(names(&e, &on).len(), 2);
    let all = run(&e, "restart", &Usage::default(), true);
    assert_eq!(names(&e, &all), ["Restart", "Update and restart"]);
}

#[test]
fn update_action_keyword_synonyms_when_pending() {
    let e = actions::entries();
    let r = run(&e, "update and reboot", &Usage::default(), true);
    assert_eq!(names(&e, &r), ["Update and restart"]);
    assert_eq!(
        names(&e, &run(&e, "install updates", &Usage::default(), true)).len(),
        2
    );
}

#[test]
fn frequency_bonus_lifts_a_used_entry() {
    let e = vec![app("Notepad"), app("Notes")];
    let base = run(&e, "note", &Usage::default(), false);
    assert_eq!(names(&e, &base), ["Notes", "Notepad"]);
    let mut u = Usage::default();
    u.record("", "app:Notepad", 100);
    let r = run(&e, "note", &u, false);
    assert_eq!(names(&e, &r), ["Notepad", "Notes"]);
    assert_eq!(r[0].1, 900 - 6 + 30 + 55);
}

#[test]
fn usage_decays_with_age() {
    let e = vec![app("Notepad")];
    let mut u = Usage::default();
    u.record("", "app:Notepad", 100);
    let fresh = run(&e, "notepad", &u, false)[0].1;
    let mut old = Vec::new();
    rank(&e, &fold("notepad"), &u, 128, false, &mut old);
    assert_eq!(fresh, 1000 + 30 + 55);
    assert_eq!(old[0].1, 1000 + 30 + 18); // weight 0.25: 80 × ln 1.25 = 17.9
}

#[test]
fn learned_pick_adds_300_for_the_exact_query_only() {
    let e = vec![app("Calculator"), app("Camera")];
    let mut u = Usage::default();
    u.record("ca", "app:Camera", 100);
    let r = run(&e, "ca", &u, false);
    assert_eq!(e[r[0].0].name, "Camera");
    assert_eq!(r[0].1, 900 - 8 + 30 + 55 + 300);
    // Another query does not get the learned bonus.
    let r = run(&e, "cal", &u, false);
    assert_eq!(e[r[0].0].name, "Calculator");
    let r = run(&e, "came", &u, false);
    assert_eq!(r[0].1, 900 - 4 + 30 + 55);
}

#[test]
fn learned_pick_never_resurrects_a_non_match() {
    let e = vec![app("Notepad")];
    let mut u = Usage::default();
    u.record("zz", "app:Notepad", 100);
    assert!(run(&e, "zz", &u, false).is_empty());
}

#[test]
fn uninstallers_lose_200() {
    let e = vec![app("Uninstall Foo"), app("Foo Uninstaller")];
    let r = run(&e, "foo", &Usage::default(), false);
    assert_eq!(names(&e, &r), ["Foo Uninstaller", "Uninstall Foo"]);
    assert_eq!(r[1].1, 800 + 30 - 200);
}

#[test]
fn ties_go_to_usage_then_short_name_then_alphabetical() {
    let e = vec![
        entry("a", Kind::Setting, "Bbb", &[]),
        entry("b", Kind::Setting, "Aaa", &[]),
        entry("c", Kind::Setting, "Cc", &[]),
        entry("d", Kind::Setting, "Ddd", &[]),
    ];
    // All exact-level equal? Use a keyword-less common query: single letter "" is not equal; use word prefix instead.
    let e: Vec<Entry> = e
        .into_iter()
        .map(|mut x| {
            x.keywords = vec![fold("zz")];
            x
        })
        .collect();
    let r = run(&e, "zz", &Usage::default(), false);
    // Equal scores (keyword exact 850): short name first, then alphabetical.
    assert_eq!(names(&e, &r), ["Cc", "Aaa", "Bbb", "Ddd"]);
    // Usage weight comes before the name length. A pick 200 days old weighs a little (0.5^(200/14)) but its bonus
    // rounds to 0, so the scores stay equal and only the tie-break can lift "Ddd".
    let mut u = Usage::default();
    u.record("", "d:Ddd", 100);
    assert!(u.weight("d:Ddd", 300) > 0.0);
    assert_eq!(u.bonus("d:Ddd", 300), 0);
    let mut r = Vec::new();
    rank(&e, &fold("zz"), &u, 300, false, &mut r);
    assert!(r.iter().all(|(_, score)| *score == r[0].1));
    assert_eq!(names(&e, &r), ["Ddd", "Cc", "Aaa", "Bbb"]);
}

#[test]
fn queries_of_only_separators_and_spaces_match_nothing() {
    let e = vec![app("Notepad"), app("Visual Studio Code"), app("a-b_c.d")];
    for q in [".", "-", "_", "- .", " . ", "...", "\t"] {
        assert!(run(&e, q, &Usage::default(), true).is_empty(), "{q:?}");
    }
    // A separator next to a word character still searches.
    assert_eq!(run(&e, "-note", &Usage::default(), false).len(), 1);
}

#[test]
fn no_break_and_ideographic_spaces_separate_words_in_a_query() {
    let e = vec![app("Visual Studio Code"), app("Notepad")];
    for q in ["visual\u{a0}studio", "visual\u{3000}studio", "code\u{a0}"] {
        assert_eq!(
            names(&e, &run(&e, q, &Usage::default(), false)),
            ["Visual Studio Code"],
            "{q:?}"
        );
    }
}

#[test]
fn actions_need_two_folded_characters() {
    let e = actions::entries();
    // "a" is a word prefix of "and" in the update actions and of "Update and restart": still no row.
    assert!(run(&e, "a", &Usage::default(), true).is_empty());
    assert!(run(&e, "l", &Usage::default(), true).is_empty());
    assert!(run(&e, "u", &Usage::default(), true).is_empty());
    // Spaces and separators are not characters: one letter with a space is still one letter.
    for q in ["a ", " l", "s ", " a ", "l.", "-s", "l\u{a0}"] {
        assert!(run(&e, q, &Usage::default(), true).is_empty(), "{q:?}");
    }
    // Two characters are enough.
    assert_eq!(
        names(&e, &run(&e, "lo", &Usage::default(), true)),
        ["Lock", "Sign out"]
    );
    // Other kinds still match one character.
    let apps = vec![app("Alpha")];
    assert_eq!(run(&apps, "a", &Usage::default(), true).len(), 1);
}

#[test]
fn rank_is_stable_for_identical_entries() {
    let e = vec![app("Same"), app("Same")];
    let r = run(&e, "same", &Usage::default(), false);
    assert_eq!(r.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [0, 1]);
}

#[test]
fn three_thousand_entries_rank_in_under_30_ms() {
    let mut e: Vec<Entry> = Vec::new();
    let words = [
        "Visual", "Studio", "Code", "Photo", "Editor", "Notes", "Calendar", "Mail", "Terminal",
        "Settings",
    ];
    for i in 0..3000usize {
        let name = format!(
            "{} {} {}{}",
            words[i % 10],
            words[(i / 10) % 10],
            words[(i / 100) % 10],
            i
        );
        let mut en = app(&name);
        en.keywords = vec![fold(&format!("{}{}", words[i % 10].to_lowercase(), i))];
        en.key = format!("app:{i}");
        e.push(en);
    }
    let mut u = Usage::default();
    for i in (0..3000).step_by(7) {
        u.record("x", &format!("app:{i}"), 90);
    }
    let mut out = Vec::new();
    // Time the worst queries: short ones match most, fuzzy ones scan everything.
    for q in ["v", "vsc", "stdc", "zzzq", "e c m"] {
        let query = fold(q);
        let start = std::time::Instant::now();
        rank(&e, &query, &u, 100, true, &mut out);
        let ms = start.elapsed().as_millis();
        assert!(ms < 30, "query {q:?} took {ms} ms for {} hits", out.len());
    }
}

#[test]
fn window_kind_ranks_below_apps_and_above_actions() {
    assert_eq!(kind_bonus(Kind::Window), -30);
    assert!(kind_bonus(Kind::App) > kind_bonus(Kind::Window));
    assert!(kind_bonus(Kind::Window) > kind_bonus(Kind::Action));
    for kind in [Kind::Command, Kind::Process, Kind::Web] {
        assert_eq!(kind_bonus(kind), 0);
    }
    let e = vec![
        entry("win", Kind::Window, "Notes", &[]),
        entry("app", Kind::App, "Notes", &[]),
    ];
    let r = run(&e, "notes", &Usage::default(), false);
    assert_eq!(r, [(1, 1030), (0, 970)]);
}
