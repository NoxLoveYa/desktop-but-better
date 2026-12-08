use super::*;
use crate::fold::fold;

fn s(name: &str, query: &str) -> Option<(Tier, i32)> {
    score(&fold(name), &fold(query))
}

#[test]
fn exact() {
    assert_eq!(s("Notepad", "notepad"), Some((Tier::Exact, 1000)));
    assert_eq!(s("Notepad", "NOTEPAD"), Some((Tier::Exact, 1000)));
}

#[test]
fn prefix_loses_two_per_extra_char_up_to_fifty() {
    assert_eq!(s("Notepad", "note"), Some((Tier::Prefix, 894)));
    assert_eq!(s("Notepad", "notepa"), Some((Tier::Prefix, 898)));
    let long = "Notepad with a very long name indeed";
    assert_eq!(s(long, "note"), Some((Tier::Prefix, 850)));
}

#[test]
fn word_prefix_later_word_and_words_in_order() {
    assert_eq!(
        s("Visual Studio Code", "stu"),
        Some((Tier::WordPrefix, 800))
    );
    assert_eq!(
        s("Visual Studio Code", "studio c"),
        Some((Tier::WordPrefix, 800))
    );
    assert_eq!(
        s("Visual Studio Code", "vis cod"),
        Some((Tier::WordPrefix, 800))
    );
    // Order matters: "code vis" does not prefix words in order.
    assert_ne!(
        s("Visual Studio Code", "code vis").map(|t| t.0),
        Some(Tier::WordPrefix)
    );
    // A name word may be used once.
    assert_ne!(
        s("Visual Studio", "vis vis").map(|t| t.0),
        Some(Tier::WordPrefix)
    );
}

#[test]
fn camel_case_words_count_as_words() {
    assert_eq!(s("VSCode", "code"), Some((Tier::WordPrefix, 800)));
    assert_eq!(s("VSCode", "vs co"), Some((Tier::WordPrefix, 800)));
}

#[test]
fn initials() {
    assert_eq!(s("Visual Studio Code", "vsc"), Some((Tier::Initials, 700)));
    assert_eq!(
        s("Windows Terminal Preview", "wtp"),
        Some((Tier::Initials, 700))
    );
    // Separators of the query are ignored; part of the initials is not enough.
    assert_eq!(s("Visual Studio Code", "vs c"), Some((Tier::Initials, 700)));
    assert_eq!(s("Visual Studio Code", "vs"), None);
}

#[test]
fn substring_inside_a_word() {
    assert_eq!(s("Notepad", "tep"), Some((Tier::Substring, 500)));
    assert_eq!(s("Calculator", "cul"), Some((Tier::Substring, 500)));
}

#[test]
fn fuzzy_needs_three_chars_and_a_tight_span() {
    // "ntp" in "notepad": n..t..p (skips o, e), span 5, 2 skipped.
    assert_eq!(s("Notepad", "ntp"), Some((Tier::Fuzzy, 270)));
    // Two characters never match fuzzily.
    assert_eq!(s("Notepad", "np"), None);
    // Span 12 > 3 × 3.
    assert_eq!(s("Xa bbbbbbb c", "xac"), None);
}

#[test]
fn fuzzy_picks_the_shortest_span() {
    // Greedy from the first "a" would take a..b..c (span 7); the second window "abc" is tight (substring).
    assert_eq!(s("axxbxxcabc", "abc").map(|t| t.0), Some(Tier::Substring));
    // No contiguous run, a tight second window "axbxc" after a first one that is too wide.
    assert_eq!(s("axxxxxxbxc axbxc", "abc"), Some((Tier::Fuzzy, 270)));
}

#[test]
fn fuzzy_floor() {
    // Span 10 for q 4: 6 skipped -> 300 - 90; q 8 with 14 skipped: floor 150.
    assert_eq!(s("axxbxxcxxd", "abcd"), Some((Tier::Fuzzy, 210)));
    let name = "axxxxbxxxxcxxxxdxxxxexxxxfxxxxgxxxxh";
    assert_eq!(s(name, "abcdefgh"), None, "span 36 over 3 x 8");
    let name = "axxbxxcxxdxxexxfxxgxxh";
    assert_eq!(s(name, "abcdefgh"), Some((Tier::Fuzzy, 150)));
}

#[test]
fn tier_order_is_the_strength_order() {
    assert!(Tier::Exact > Tier::Prefix);
    assert!(Tier::Prefix > Tier::WordPrefix);
    assert!(Tier::WordPrefix > Tier::Initials);
    assert!(Tier::Initials > Tier::Substring);
    assert!(Tier::Substring > Tier::Fuzzy);
    assert!(Tier::WordPrefix.is_strong());
    assert!(!Tier::Initials.is_strong());
}

#[test]
fn diacritics_fold_on_both_sides() {
    assert_eq!(s("Cafe\u{301}", "cafe"), Some((Tier::Exact, 1000)));
    assert_eq!(s("Cafe", "cafe\u{301}"), Some((Tier::Exact, 1000)));
}

#[test]
fn no_match_and_empty_query() {
    assert_eq!(s("Notepad", "zzz"), None);
    assert_eq!(s("Notepad", ""), None);
    assert_eq!(s("", "a"), None);
}

#[test]
fn a_query_of_only_separators_and_spaces_matches_nothing() {
    for q in [".", "-", "_", "- .", " ", "..", "\t"] {
        for name in ["Notepad", "a-b_c.d", "Visual Studio Code", "."] {
            assert_eq!(s(name, q), None, "{name:?} {q:?}");
        }
    }
    assert!(!has_word_chars(&fold("- .")));
    assert!(!has_word_chars(&fold("\u{a0}\u{3000}")));
    assert!(has_word_chars(&fold("-a")));
    // No query words: nothing prefixes in order, whatever the name.
    assert!(!words_prefix_in_order(&fold("Notepad"), &fold(" - ")));
}

#[test]
fn any_whitespace_splits_the_words_of_a_name_and_a_query() {
    let vsc = "Visual Studio Code";
    for q in ["visual\u{a0}studio", "visual\u{3000}studio", "vis\tcod"] {
        assert_eq!(s(vsc, q), Some((Tier::WordPrefix, 800)), "{q:?}");
    }
    assert_eq!(s(vsc, "code\u{a0}"), Some((Tier::WordPrefix, 800)));
    assert_eq!(s(vsc, "\u{3000}code"), Some((Tier::WordPrefix, 800)));
    // The same words in a name that uses a no-break space.
    assert_eq!(
        s("Visual\u{a0}Studio Code", "studio"),
        Some((Tier::WordPrefix, 800))
    );
    assert_eq!(s("Visual\u{a0}Studio", "vs"), Some((Tier::Initials, 700)));
}

#[test]
fn a_hand_built_folded_with_bad_offsets_does_not_panic() {
    // 99 is past the end; 1 is inside the two-byte "é".
    let name = Folded {
        text: "éa".into(),
        word_starts: vec![0, 1, 99],
    };
    let query = Folded {
        text: "a".into(),
        word_starts: Vec::new(),
    };
    assert_eq!(score(&name, &query).map(|t| t.0), Some(Tier::Substring));
}

#[test]
fn hand_built_folded_without_word_starts_is_one_word() {
    let name = Folded {
        text: "abc".into(),
        word_starts: Vec::new(),
    };
    let query = Folded {
        text: "ab".into(),
        word_starts: Vec::new(),
    };
    assert_eq!(score(&name, &query).map(|t| t.0), Some(Tier::Prefix));
}
