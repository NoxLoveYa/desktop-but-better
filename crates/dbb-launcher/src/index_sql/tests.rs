use super::*;

const HEAD: &str =
    "SELECT TOP 6 System.ItemPathDisplay, System.ItemNameDisplay, System.ItemTypeText, \
                    System.DateModified, System.Kind FROM SystemIndex WHERE SCOPE='file:'";
const TAIL: &str = " AND System.ItemType <> '.lnk' ORDER BY System.Search.Rank DESC";

/// The text of every `CONTAINS` phrase in `sql`.
fn phrases(sql: &str) -> Vec<&str> {
    sql.split("CONTAINS(System.FileName, '\"")
        .skip(1)
        .map(|rest| rest.split("*\"')").next().unwrap())
        .collect()
}

#[test]
fn one_word_gives_the_documented_statement() {
    let sql = build(&["report"], 6).unwrap();
    assert_eq!(
        sql,
        format!("{HEAD} AND CONTAINS(System.FileName, '\"report*\"'){TAIL}")
    );
}

#[test]
fn several_words_are_anded() {
    let sql = build(&["annual", "report.docx"], 6).unwrap();
    assert_eq!(phrases(&sql), ["annual", "report.docx"]);
    assert!(sql.starts_with(HEAD) && sql.ends_with(TAIL));
}

#[test]
fn the_word_cap_is_five() {
    let sql = build(&["a", "b", "c", "d", "e", "f", "g"], 6).unwrap();
    assert_eq!(phrases(&sql), ["a", "b", "c", "d", "e"]);
}

#[test]
fn empty_words_do_not_count_toward_the_cap() {
    let sql = build(&["'", "a", "()", "b", "", "c", ";", "d", "e", "f"], 6).unwrap();
    assert_eq!(phrases(&sql), ["a", "b", "c", "d", "e"]);
}

#[test]
fn no_usable_word_gives_none() {
    assert_eq!(build(&[], 6), None);
    assert_eq!(build(&[""], 6), None);
    assert_eq!(build(&["'\";()*"], 6), None);
}

#[test]
fn limit_zero_gives_none_and_big_limits_are_clamped() {
    assert_eq!(build(&["a"], 0), None);
    assert!(build(&["a"], 1).unwrap().contains("TOP 1 "));
    assert!(build(&["a"], 25).unwrap().contains("TOP 25 "));
    assert!(build(&["a"], u32::MAX).unwrap().contains("TOP 100 "));
}

#[test]
fn the_whitelist_keeps_letters_digits_dot_hyphen_underscore() {
    let sql = build(&["Mañana_2.0-final"], 6).unwrap();
    assert_eq!(phrases(&sql), ["Mañana_2.0-final"]);
    let sql = build(&["日本語ファイル"], 6).unwrap();
    assert_eq!(phrases(&sql), ["日本語ファイル"]);
}

#[test]
fn hostile_words_cannot_reach_the_statement() {
    let hostile = [
        "a'b",
        "a\"b",
        "x*",
        "*",
        "'; DROP TABLE SystemIndex; --",
        "a--b",
        "--",
        "a;b",
        "(a)",
        "a) OR (1=1",
        "' OR 1=1 --",
        "\" OR \"\"=\"",
        "a\\b",
        "a%b",
        "a b",
        "a\nb",
        "a\0b",
        "a/*c*/b",
        "NEAR",
        "\u{ff07}x",
        "\u{2bc}x\u{2bc}",
        "a\u{2b9}b",
        "\u{2ba} OR \u{2ba}",
        "\u{1c0}\u{1c1}\u{1c2}\u{1c3}",
        "-",
        ".",
        "_",
    ];
    for h in hostile {
        let Some(sql) = build(&[h], 6) else { continue };
        let inner = phrases(&sql);
        assert_eq!(inner.len(), 1, "{h:?}");
        for c in inner[0].chars() {
            assert!(
                (c.is_alphanumeric() || matches!(c, '.' | '-' | '_'))
                    && !matches!(c, '\u{2b0}'..='\u{2ff}' | '\u{1c0}'..='\u{1c3}'),
                "{h:?} leaked {c:?}"
            );
        }
        assert!(inner[0].chars().any(char::is_alphanumeric), "{h:?}");
        assert!(!inner[0].contains("--"), "{h:?}");
        // the frame is intact: exactly the quotes and parentheses the builder writes
        assert_eq!(sql.matches('\'').count(), 2 + 2 + 2, "{h:?}");
        assert_eq!(sql.matches('"').count(), 2, "{h:?}");
        assert_eq!(sql.matches('(').count(), 1, "{h:?}");
        assert_eq!(sql.matches(')').count(), 1, "{h:?}");
        assert_eq!(sql.matches(';').count(), 0, "{h:?}");
        assert_eq!(sql.matches('*').count(), 1, "{h:?}");
        assert!(!sql.contains("--"), "{h:?}");
    }
}

#[test]
fn quote_semicolon_and_comment_input_is_neutralised() {
    let sql = build(&["'; DROP TABLE SystemIndex; --"], 6).unwrap();
    // inside one word the stripped characters vanish, the rest stays in the quoted phrase
    assert_eq!(phrases(&sql), ["DROPTABLESystemIndex-"]);
    let sql = build(&["'", ";", "DROP", "TABLE", "--"], 6).unwrap();
    assert_eq!(phrases(&sql), ["DROP", "TABLE"]);
    assert!(!sql.contains("--"));
}

#[test]
fn words_with_no_letter_or_digit_are_dropped() {
    for w in ["-", "--", ".", "..", "_", "-._", "'-'", "\u{2d0}-"] {
        assert_eq!(sanitize(w), "", "{w:?}");
        assert_eq!(build(&[w], 6), None, "{w:?}");
    }
    let sql = build(&["-", "a", ".", "b-", "_c", "_"], 6).unwrap();
    assert_eq!(phrases(&sql), ["a", "b-", "_c"]);
    assert_eq!(sanitize("1"), "1");
}

#[test]
fn quote_look_alikes_are_refused() {
    // spacing modifier letters (U+02B0 to U+02FF) and the click letters U+01C0 to U+01C3
    for c in [
        '\u{2b0}', '\u{2bc}', '\u{2ba}', '\u{2c8}', '\u{2ee}', '\u{2ff}', '\u{1c0}', '\u{1c3}',
    ] {
        assert_eq!(sanitize(&format!("a{c}b")), "ab", "{c:?}");
    }
    // the letters next to the ranges stay
    assert_eq!(sanitize("\u{1c4}\u{2af}\u{300}"), "\u{1c4}\u{2af}");
}

#[test]
fn sql_words_stay_inside_their_quoted_phrase() {
    let sql = build(&["OR", "AND", "select"], 6).unwrap();
    assert_eq!(phrases(&sql), ["OR", "AND", "select"]);
    assert_eq!(sql.matches(" OR ").count(), 0);
    assert_eq!(sql.matches(" AND CONTAINS(").count(), 3);
}

#[test]
fn long_words_are_cut() {
    let long = "a".repeat(500);
    let sql = build(&[&long], 6).unwrap();
    assert_eq!(phrases(&sql)[0].chars().count(), 64);
    let wide = "é".repeat(500);
    let sql = build(&[&wide], 6).unwrap();
    assert_eq!(phrases(&sql)[0].chars().count(), 64);
}

#[test]
fn hyphen_runs_collapse() {
    assert_eq!(sanitize("a---b-c"), "a-b-c");
    assert_eq!(sanitize("-a-"), "-a-");
    assert_eq!(sanitize("a-'-b"), "a-b");
}
