use super::*;

#[test]
fn a_program_name_with_whitespace_is_quoted_so_split_keeps_it_whole() {
    assert_eq!(quote_program("notepad"), "notepad");
    assert_eq!(quote_program("my tool"), "\"my tool\"");
    assert_eq!(quote_program("a\tb"), "\"a\tb\"");
    let line = quote_program("my tool");
    let parts = split(&line, |_| false).expect("a line");
    assert_eq!((parts.file.as_str(), parts.args.as_str()), ("my tool", ""));
    assert_eq!(
        Completion::Program("my tool".to_owned()).tab_text(),
        "\"my tool\" "
    );
}

fn sp(line: &str, existing: &[&str]) -> Option<(String, String)> {
    split(line, |p| existing.contains(&p)).map(|s| (s.file, s.args))
}

fn pair(file: &str, args: &str) -> Option<(String, String)> {
    Some((file.to_owned(), args.to_owned()))
}

#[test]
fn quoted_path_with_arguments() {
    assert_eq!(
        sp(r#""C:\Program Files\App\app.exe" -x "a b""#, &[]),
        pair(r"C:\Program Files\App\app.exe", r#"-x "a b""#)
    );
    assert_eq!(sp(r#""C:\a b\c.txt""#, &[]), pair(r"C:\a b\c.txt", ""));
    assert_eq!(sp(r#""unclosed path"#, &[]), pair("unclosed path", ""));
    assert_eq!(sp(r#""""#, &[]), None);
}

#[test]
fn unquoted_existing_path_with_spaces_is_one_file() {
    let path = r"C:\Program Files\App\app.exe";
    assert_eq!(sp(path, &[path]), pair(path, ""));
}

#[test]
fn urls_and_shell_schemes_are_one_file() {
    assert_eq!(sp("https://x y", &[]), pair("https://x y", ""));
    assert_eq!(sp("shell:startup", &[]), pair("shell:startup", ""));
    assert_eq!(
        sp("ms-settings:display", &[]),
        pair("ms-settings:display", "")
    );
    assert_eq!(sp("mailto:a@b.c", &[]), pair("mailto:a@b.c", ""));
    assert_eq!(
        sp("shell:Common Startup", &[]),
        pair("shell:Common Startup", "")
    );
}

#[test]
fn a_drive_letter_is_not_a_scheme() {
    assert_eq!(sp(r"C:\x y.txt", &[]), pair(r"C:\x", "y.txt"));
    assert_eq!(sp(r"C:\x y.txt", &[r"C:\x y.txt"]), pair(r"C:\x y.txt", ""));
}

#[test]
fn first_word_is_the_file() {
    assert_eq!(sp("notepad a.txt", &[]), pair("notepad", "a.txt"));
    assert_eq!(sp("  cmd   /k  ver  ", &[]), pair("cmd", "/k  ver"));
    assert_eq!(sp("calc", &[]), pair("calc", ""));
}

#[test]
fn empty_and_blank_lines_give_nothing() {
    assert_eq!(sp("", &[]), None);
    assert_eq!(sp("   \t ", &[]), None);
}

fn words() -> RunWords {
    RunWords::new(
        [
            "notepad", "Notepad", "node", "Nodejs", "NOTIFY", "chrome", "cmd", "", "  ",
        ]
        .map(str::to_owned),
    )
}

fn hist(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|l| (*l).to_owned()).collect()
}

fn texts(c: &[Completion]) -> Vec<&str> {
    c.iter().map(Completion::text).collect()
}

#[test]
fn run_words_dedupe_and_sort_short_first() {
    let w = words();
    assert_eq!(w.len(), 6);
    assert!(!w.is_empty());
    assert_eq!(
        w.starting_with("NO", 10),
        ["node", "Nodejs", "NOTIFY", "Notepad"]
    );
    assert_eq!(w.starting_with("no", 2).len(), 2);
    assert!(w.starting_with("", 5).is_empty());
    assert!(w.starting_with("zzz", 5).is_empty());
    assert!(RunWords::default().is_empty());
}

#[test]
fn history_comes_first_newest_first_case_insensitive_and_capped() {
    let h = hist(&["Note a", "ping", "note b", "NOTE c", "note d", "note e"]);
    let c = completions("note", &h, &RunWords::default());
    assert_eq!(texts(&c), ["note e", "note d", "NOTE c"]);
    assert_eq!(
        c[0],
        Completion::History {
            index: 5,
            line: "note e".to_owned()
        }
    );
}

#[test]
fn programs_follow_history_before_the_first_space_only() {
    let h = hist(&["notepad a.txt"]);
    let c = completions("no", &h, &words());
    assert_eq!(texts(&c), ["notepad a.txt", "node", "Nodejs", "NOTIFY"]);
    assert_eq!(c[1], Completion::Program("node".to_owned()));
    let spaced = completions("notepad ", &h, &words());
    assert_eq!(texts(&spaced), ["notepad a.txt"]);
}

#[test]
fn a_program_equal_to_a_shown_history_line_is_not_repeated() {
    let h = hist(&["node"]);
    let c = completions("no", &h, &words());
    assert_eq!(texts(&c), ["node", "Nodejs", "NOTIFY", "Notepad"]);
}

#[test]
fn total_is_at_most_six() {
    let h = hist(&["a1", "a2", "a3", "a4"]);
    let many = RunWords::new((0..10).map(|i| format!("a{i}x")));
    let c = completions("a", &h, &many);
    assert_eq!(c.len(), MAX_COMPLETIONS);
    assert_eq!(texts(&c)[..3], ["a4", "a3", "a2"]);
}

#[test]
fn empty_line_gives_the_six_newest_history_lines() {
    let h = hist(&["1", "2", "3", "4", "5", "6", "7", "8"]);
    let c = completions("", &h, &words());
    assert_eq!(texts(&c), ["8", "7", "6", "5", "4", "3"]);
    assert_eq!(texts(&completions("  ", &h, &words())), texts(&c));
}

#[test]
fn tab_text_adds_a_space_after_a_program_only() {
    assert_eq!(Completion::Program("node".to_owned()).tab_text(), "node ");
    let h = Completion::History {
        index: 0,
        line: "ping x".to_owned(),
    };
    assert_eq!(h.tab_text(), "ping x");
}
