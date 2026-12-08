use super::*;

#[test]
fn lower_cases_and_keeps_the_text() {
    let f = fold("Visual Studio Code");
    assert_eq!(f.text, "visual studio code");
    assert_eq!(f.word_starts, vec![0, 7, 14]);
}

#[test]
fn drops_combining_marks_of_decomposed_text() {
    // "Café" as NFD: e + U+0301.
    assert_eq!(fold("Cafe\u{301}").text, "cafe");
    // Marks of the other listed blocks.
    assert_eq!(fold("a\u{1AB0}b\u{1DC0}c\u{20D0}d\u{FE20}").text, "abcd");
    // A letter next to the block edges is kept.
    assert_eq!(fold("\u{2FF}\u{370}").text, "\u{2FF}\u{371}");
}

#[test]
fn camel_case_words_split() {
    assert_eq!(fold("VSCode").word_starts, vec![0, 2]);
    assert_eq!(fold("iPhone").word_starts, vec![0, 1]);
    assert_eq!(fold("XMLParser").word_starts, vec![0, 3]);
    assert_eq!(fold("PowerPoint").word_starts, vec![0, 5]);
    assert_eq!(fold("NOTEPAD").word_starts, vec![0]);
}

#[test]
fn separators_split_words_and_stay_in_the_text() {
    let f = fold("foo-bar_baz.exe  x");
    assert_eq!(f.text, "foo-bar_baz.exe  x");
    assert_eq!(f.word_starts, vec![0, 4, 8, 12, 17]);
    assert_eq!(fold("  a").word_starts, vec![2]);
}

#[test]
fn any_whitespace_splits_words() {
    assert_eq!(fold("visual\u{a0}studio").word_starts, vec![0, 8]);
    assert_eq!(fold("visual\u{3000}studio").word_starts, vec![0, 9]);
    assert_eq!(fold("a\tb\u{2003}c").word_starts, vec![0, 2, 6]);
    assert!(is_separator('\u{a0}') && is_separator('\t') && is_separator('\u{3000}'));
    assert!(!is_separator('a') && !is_separator('+'));
}

#[test]
fn empty_and_marks_only() {
    assert_eq!(fold(""), Folded::default());
    assert_eq!(fold("\u{301}"), Folded::default());
}

#[test]
fn word_starts_are_byte_offsets() {
    let f = fold("Ünï Code");
    assert_eq!(f.text, "ünï code");
    let second = f.word_starts[1] as usize;
    assert_eq!(&f.text[second..], "code");
}

#[test]
fn dotted_capital_i_loses_its_mark_after_lowering() {
    assert_eq!(fold("\u{130}stanbul").text, "istanbul");
}
