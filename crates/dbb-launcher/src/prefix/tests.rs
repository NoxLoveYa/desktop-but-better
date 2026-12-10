use super::*;

#[test]
fn run_prefix_keeps_the_line_trimmed_at_the_start_only() {
    assert_eq!(parse(">x", true), Mode::Run("x"));
    assert_eq!(parse(">  notepad a ", true), Mode::Run("notepad a "));
    assert_eq!(parse(">", true), Mode::Run(""));
}

#[test]
fn full_width_prefixes_count_as_ascii() {
    assert_eq!(parse("\u{FF1E}x", true), Mode::Run("x"));
    assert_eq!(parse("\u{FF1F}x y", true), Mode::Web("x y"));
    assert_eq!(parse("\u{FF1D}1+1", true), Mode::Calc("1+1"));
}

#[test]
fn web_and_calc_trim_both_ends() {
    assert_eq!(parse("?  a b  ", true), Mode::Web("a b"));
    assert_eq!(parse("?", true), Mode::Web(""));
    assert_eq!(parse("=1+1", true), Mode::Calc("1+1"));
    assert_eq!(parse("= 2024 ", true), Mode::Calc("2024"));
}

#[test]
fn kill_needs_the_word_and_a_space_or_tab() {
    assert_eq!(parse("kill x", true), Mode::Kill("x"));
    assert_eq!(parse("KILL\tx", true), Mode::Kill("x"));
    assert_eq!(parse("Kill  chrome ", true), Mode::Kill("chrome"));
    assert_eq!(parse("kill ", true), Mode::Kill(""));
    assert_eq!(parse("kill 4312", true), Mode::Kill("4312"));
}

#[test]
fn near_misses_are_searches() {
    for raw in [
        "kill", "killer", "killx", " >x", " kill x", "c++", "what?", "", "x=1", "kil l",
    ] {
        assert_eq!(parse(raw, true), Mode::Search, "{raw:?}");
    }
}

#[test]
fn multibyte_text_never_panics() {
    for raw in [
        "kïll x",
        "kil\u{301}l x",
        "é",
        "日本語",
        "\u{FF1E}",
        "k\u{FF1E}",
    ] {
        let _ = parse(raw, true);
    }
}

#[test]
fn commands_off_is_always_search() {
    for raw in [">x", "?x", "=1+1", "kill x", "\u{FF1E}x"] {
        assert_eq!(parse(raw, false), Mode::Search, "{raw:?}");
    }
}
