use super::*;

#[test]
fn a_fresh_pick_weighs_one() {
    let mut u = Usage::default();
    u.record("note", "app:n", 100);
    assert!((u.weight("app:n", 100) - 1.0).abs() < 1e-9);
    assert_eq!(u.bonus("app:n", 100), 55); // 80 × ln 2
    assert_eq!(u.bonus("app:other", 100), 0);
}

#[test]
fn weight_halves_every_fourteen_days() {
    let mut u = Usage::default();
    u.record("", "app:n", 100);
    assert!((u.weight("app:n", 114) - 0.5).abs() < 1e-9);
    assert!((u.weight("app:n", 128) - 0.25).abs() < 1e-9);
    // A day in the past (clock moved back) does not grow the weight.
    assert!((u.weight("app:n", 90) - 1.0).abs() < 1e-9);
}

#[test]
fn repeated_picks_add_after_decay() {
    let mut u = Usage::default();
    u.record("", "k", 0);
    u.record("", "k", 14);
    assert!((u.weight("k", 14) - 1.5).abs() < 1e-9);
    // Recording an older day keeps the later day and does not lose the weight.
    u.record("", "k", 10);
    assert!((u.weight("k", 14) - 2.5).abs() < 0.1);
}

#[test]
fn bonus_is_capped_at_250() {
    let mut u = Usage::default();
    for _ in 0..200 {
        u.record("", "k", 5);
    }
    assert_eq!(u.bonus("k", 5), 250);
}

#[test]
fn learned_pick_replaces_the_previous_one_for_the_query() {
    let mut u = Usage::default();
    u.record("ca", "app:calc", 1);
    assert_eq!(u.learned("ca"), Some("app:calc"));
    u.record("ca", "app:camera", 2);
    assert_eq!(u.learned("ca"), Some("app:camera"));
    assert_eq!(u.learned("c"), None);
}

#[test]
fn queries_of_one_to_twelve_chars_are_learned() {
    let mut u = Usage::default();
    u.record("", "a", 1);
    u.record("abcdefghijkl", "b", 1);
    u.record("abcdefghijklm", "c", 1);
    assert_eq!(u.learned(""), None);
    assert_eq!(u.learned("abcdefghijkl"), Some("b"));
    assert_eq!(u.learned("abcdefghijklm"), None);
    // The pick counts for frequency all the same.
    assert!(u.weight("a", 1) > 0.0 && u.weight("c", 1) > 0.0);
}

#[test]
fn json_round_trip() {
    let mut u = Usage::default();
    u.record("note", "app:notepad", 100);
    u.record("note", "app:notepad", 101);
    u.record("w\"q\\é\n", "set:ms-settings:network", 102);
    let text = u.to_json();
    assert!(text.starts_with("{\"version\":1,\"items\":{"));
    let back = Usage::from_json(&text).unwrap();
    assert_eq!(back.learned("note"), Some("app:notepad"));
    assert_eq!(back.learned("w\"q\\é\n"), Some("set:ms-settings:network"));
    assert!((back.weight("app:notepad", 101) - u.weight("app:notepad", 101)).abs() < 1e-3);
    assert_eq!(back.to_json(), text);
}

#[test]
fn documented_shape_is_read() {
    let u = Usage::from_json(r#"{"version":1,"items":{"app:a":[2.5,40]},"picks":{"a":"app:a"}}"#)
        .unwrap();
    assert!((u.weight("app:a", 40) - 2.5).abs() < 1e-9);
    assert_eq!(u.learned("a"), Some("app:a"));
}

#[test]
fn damaged_files_give_none() {
    for bad in [
        "",
        "not json",
        "{",
        "[]",
        "null",
        "{\"version\":2,\"items\":{\"a\":[1,1]},\"picks\":{}}",
        "{\"items\":{\"a\":[1,1]}}",
        "{\"version\":1,\"items\":{\"a\":[1,1]},\"picks\":{}} trailing",
        "{\"version\":1,\"items\":{\"a\":[1,1],}}",
        "{\"version\":1,\"items\":{\"a\":\"\\ud800\"}}",
        "\u{feff}{\"version\":1}",
    ] {
        assert_eq!(Usage::from_json(bad), None, "{bad:?}");
    }
}

#[test]
fn entries_of_the_wrong_shape_are_skipped() {
    let u = Usage::from_json(
        r#"{"version":1,"items":{"a":[1],"b":[-1,3],"c":["x",1],"d":[1,2],"e":[1,-5],"f":[1,1,1]},"picks":{"q":5,"":"k","r":"d"}}"#,
    )
    .unwrap();
    assert_eq!(u.weight("a", 0), 0.0);
    assert_eq!(u.weight("b", 3), 0.0);
    assert!(u.weight("d", 2) > 0.9);
    assert_eq!(u.weight("e", 0), 0.0);
    assert_eq!(u.weight("f", 1), 0.0);
    assert_eq!(u.learned("q"), None);
    assert_eq!(u.learned(""), None);
    assert_eq!(u.learned("r"), Some("d"));
}

#[test]
fn hostile_nesting_is_refused_without_a_crash() {
    let deep = format!(
        "{{\"version\":1,\"x\":{}{}}}",
        "[".repeat(5000),
        "]".repeat(5000)
    );
    assert_eq!(Usage::from_json(&deep), None);
}

#[test]
fn unicode_escapes_in_the_file_are_read() {
    let u = Usage::from_json(
        "{\"version\":1,\"items\":{},\"picks\":{\"\\u00e9\\ud83d\\ude00\":\"k\"}}",
    )
    .unwrap();
    assert_eq!(u.learned("é😀"), Some("k"));
}

#[test]
fn items_are_capped_at_500_dropping_the_least_recent() {
    let mut u = Usage::default();
    for i in 0..520u32 {
        u.record("", &format!("k{i:03}"), i);
    }
    assert_eq!(u.items.len(), MAX_ITEMS);
    assert_eq!(u.weight("k000", 519), 0.0);
    assert_eq!(u.weight("k019", 519), 0.0);
    assert!(u.weight("k020", 519) > 0.0);
    assert!(u.weight("k519", 519) > 0.9);
    // The cap also holds for a file that is too large.
    let items: Vec<String> = (0..600).map(|i| format!("\"k{i:03}\":[1,{i}]")).collect();
    let text = format!(
        "{{\"version\":1,\"items\":{{{}}},\"picks\":{{}}}}",
        items.join(",")
    );
    let loaded = Usage::from_json(&text).unwrap();
    assert_eq!(loaded.items.len(), MAX_ITEMS);
    assert!(loaded.weight("k599", 599) > 0.0 && loaded.weight("k099", 599) == 0.0);
}

#[test]
fn picks_are_capped_at_300_dropping_the_least_recent() {
    let mut u = Usage::default();
    for i in 0..320 {
        u.record(&format!("q{i}"), "k", 1);
    }
    assert_eq!(u.picks.len(), MAX_PICKS);
    assert_eq!(u.learned("q0"), None);
    assert_eq!(u.learned("q19"), None);
    assert_eq!(u.learned("q20"), Some("k"));
    assert_eq!(u.learned("q319"), Some("k"));
    // Picking an old query again makes it the most recent.
    u.record("q20", "k", 1);
    u.record("new", "k", 1);
    assert_eq!(u.learned("q20"), Some("k"));
    assert_eq!(u.learned("q21"), None);
    // A file with too many picks keeps the last 300.
    let picks: Vec<String> = (0..400).map(|i| format!("\"q{i}\":\"k\"")).collect();
    let text = format!(
        "{{\"version\":1,\"items\":{{}},\"picks\":{{{}}}}}",
        picks.join(",")
    );
    let loaded = Usage::from_json(&text).unwrap();
    assert_eq!(loaded.picks.len(), MAX_PICKS);
    assert_eq!(loaded.learned("q99"), None);
    assert_eq!(loaded.learned("q100"), Some("k"));
}

#[test]
fn a_file_with_no_picks_or_items_is_still_a_history() {
    assert_eq!(Usage::from_json(r#"{"version":1}"#), Some(Usage::default()));
}

#[test]
fn a_huge_file_loads_in_linear_time() {
    let items: Vec<String> = (0..20_000)
        .map(|i| format!("\"app:{i}\":[1.5,{}]", i % 400))
        .collect();
    let picks: Vec<String> = (0..20_000)
        .map(|i| format!("\"q{i}\":\"app:{i}\""))
        .collect();
    let text = format!(
        "{{\"version\":1,\"items\":{{{}}},\"picks\":{{{}}}}}",
        items.join(","),
        picks.join(",")
    );
    let start = std::time::Instant::now();
    let loaded = Usage::from_json(&text).unwrap();
    let ms = start.elapsed().as_millis();
    assert!(ms < 1000, "loading took {ms} ms");
    assert_eq!(loaded.items.len(), MAX_ITEMS);
    assert_eq!(loaded.picks.len(), MAX_PICKS);
    assert_eq!(loaded.learned("q19999"), Some("app:19999"));
    assert_eq!(loaded.learned("q19699"), None);
    assert_eq!(loaded.learned("q19700"), Some("app:19700"));
    // The 500 newest items stay: days 390 to 399 hold 50 each; the items of day 0 are gone.
    assert!(loaded.weight("app:399", 399) > 0.0);
    assert_eq!(loaded.weight("app:0", 399), 0.0);
}

#[test]
fn clear_forgets_everything() {
    let mut u = Usage::default();
    u.record("a", "k", 1);
    assert!(!u.is_empty());
    u.clear();
    assert!(u.is_empty());
    assert_eq!(u.learned("a"), None);
    assert_eq!(u.bonus("k", 1), 0);
}

#[test]
fn runs_round_trip_oldest_first() {
    let mut u = Usage::default();
    assert!(u.record_run("notepad a.txt"));
    assert!(u.record_run("  cmd /k ver  "));
    assert_eq!(u.runs(), ["notepad a.txt", "cmd /k ver"]);
    let back = Usage::from_json(&u.to_json()).unwrap();
    assert_eq!(back, u);
    assert!(!u.is_empty());
}

#[test]
fn a_duplicate_moves_to_the_end_case_insensitively() {
    let mut u = Usage::default();
    for line in ["a", "B", "c"] {
        u.record_run(line);
    }
    u.record_run("b");
    assert_eq!(u.runs(), ["a", "c", "b"]);
}

#[test]
fn the_fifty_first_line_drops_the_oldest() {
    let mut u = Usage::default();
    for i in 0..=MAX_RUNS {
        u.record_run(&format!("line {i}"));
    }
    assert_eq!(u.runs().len(), MAX_RUNS);
    assert_eq!(u.runs()[0], "line 1");
    assert_eq!(u.runs()[MAX_RUNS - 1], format!("line {MAX_RUNS}"));
}

#[test]
fn blank_and_long_lines_are_not_recorded() {
    let mut u = Usage::default();
    assert!(!u.record_run(""));
    assert!(!u.record_run("  \t "));
    assert!(!u.record_run(&"x".repeat(MAX_RUN_CHARS + 1)));
    assert!(u.record_run(&"x".repeat(MAX_RUN_CHARS)));
    assert_eq!(u.runs().len(), 1);
}

#[test]
fn forgetting_one_line_and_clearing() {
    let mut u = Usage::default();
    u.record_run("a");
    u.record_run("b");
    assert!(u.forget_run("A"));
    assert!(!u.forget_run("A"));
    assert_eq!(u.runs(), ["b"]);
    u.record("q", "app:x", 1);
    u.clear();
    assert!(u.runs().is_empty());
    assert!(u.is_empty());
}

#[test]
fn a_file_without_runs_loads_and_one_with_bad_runs_keeps_the_good() {
    let old = r#"{"version":1,"items":{"app:a":[1,5]},"picks":{"q":"app:a"}}"#;
    let u = Usage::from_json(old).unwrap();
    assert!(u.runs().is_empty());
    assert_eq!(u.learned("q"), Some("app:a"));
    let mixed = r#"{"version":1,"runs":["a",3,"","A","b",null]}"#;
    assert_eq!(Usage::from_json(mixed).unwrap().runs(), ["A", "b"]);
    let many: Vec<String> = (0..60).map(|i| format!("l{i}")).collect();
    let file = serde_json::json!({"version": 1, "runs": many}).to_string();
    let loaded = Usage::from_json(&file).unwrap();
    assert_eq!(loaded.runs().len(), MAX_RUNS);
    assert_eq!(loaded.runs()[0], "l10");
}

#[test]
fn without_runs_the_file_is_what_an_older_writer_wrote() {
    let mut u = Usage::default();
    u.record("q", "app:a", 3);
    let text = u.to_json();
    assert!(!text.contains("runs"));
    u.record_run("x");
    assert!(u.to_json().contains(r#""runs":["x"]"#));
}
