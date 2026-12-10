//! The whole typing path (ranking, windows, rows) over a full catalog stays quick: under 30 ms a keystroke in a debug
//! build (`docs/launcher-extras.md` §4).

use std::time::Instant;

use super::windows::win;
use super::*;
use crate::run::RunWords;

const WORDS: [&str; 10] = [
    "Visual", "Studio", "Code", "Photo", "Editor", "Notes", "Calendar", "Mail", "Terminal",
    "Settings",
];

/// The slowest keystroke of `typed`, in milliseconds.
fn worst_keystroke(s: &mut Session, typed: &str) -> u128 {
    let mut worst = 0;
    for c in typed.chars() {
        let start = Instant::now();
        s.text(&c.to_string(), &decompose, T0);
        worst = worst.max(start.elapsed().as_millis());
    }
    press(s, VK_ESCAPE);
    worst
}

#[test]
fn three_thousand_entries_and_a_hundred_windows_type_in_under_30_ms() {
    let entries: Vec<Entry> = (0..3000usize)
        .map(|i| {
            let name = format!(
                "{} {} {}{}",
                WORDS[i % 10],
                WORDS[(i / 10) % 10],
                WORDS[(i / 100) % 10],
                i
            );
            app(&format!("app:{i}"), &name, None)
        })
        .collect();
    let mut s = session_with(entries, cmd_facts());
    let windows = (0..100usize)
        .map(|i| {
            let title = format!("{} {i} - {}", WORDS[i % 10], WORDS[(i / 10) % 10]);
            win(i as i64, &title, WORDS[i % 10], None)
        })
        .collect();
    s.set_windows(windows);
    for q in ["vsc", "stdc", "zzzq", "e c m", "code 4", "notes 12"] {
        let ms = worst_keystroke(&mut s, q);
        assert!(ms < 30, "query {q:?} took {ms} ms");
    }
}

#[test]
fn the_run_mode_over_three_thousand_program_names_types_in_under_30_ms() {
    let mut s = cmd_session();
    let names = (0..3000).map(|i| format!("{}{i}", WORDS[i % 10].to_lowercase()));
    s.set_run_words(Arc::new(RunWords::new(names)));
    for q in [">v", ">vis", ">code1", ">zzzz"] {
        let ms = worst_keystroke(&mut s, q);
        assert!(ms < 30, "query {q:?} took {ms} ms");
    }
}
