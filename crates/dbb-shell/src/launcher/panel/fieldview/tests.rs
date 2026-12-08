use super::*;

/// Ten pixels a character.
fn w(s: &str) -> i32 {
    s.chars().count() as i32 * 10
}

#[test]
fn utf16_units_become_byte_offsets() {
    assert_eq!(byte_of("abc", 0), 0);
    assert_eq!(byte_of("abc", 2), 2);
    assert_eq!(byte_of("abc", 9), 3, "past the end: the end");
    // 'é' is 2 bytes and 1 unit; the emoji is 4 bytes and 2 units.
    let s = "a\u{e9}\u{1F600}b";
    assert_eq!(byte_of(s, 1), 1);
    assert_eq!(byte_of(s, 2), 3);
    assert_eq!(byte_of(s, 4), 7, "after the emoji's two units");
    assert_eq!(byte_of(s, 5), s.len());
    // A position inside a surrogate pair lands on the character after it, never in the middle.
    assert!(s.is_char_boundary(byte_of(s, 3)));
}

#[test]
fn a_short_query_starts_at_zero() {
    assert_eq!(first_visible("notepad", 7, 0, 300, &w), 0);
}

#[test]
fn typing_at_the_end_of_a_long_query_scrolls_a_character_at_a_time() {
    let text = "abcdefghijklmnopqrstuvwxyz";
    let mut start = 0;
    let mut seen = Vec::new();
    for len in 1..=text.len() {
        start = first_visible(&text[..len], len, start, 100, &w);
        seen.push(start);
    }
    // Ten characters fit; from the 11th on, the start follows one by one.
    assert_eq!(&seen[..10], &[0; 10]);
    assert_eq!(seen[10], 1);
    assert_eq!(seen[11], 2);
    assert_eq!(*seen.last().unwrap(), text.len() - 10);
    for pair in seen.windows(2) {
        assert!(pair[1] - pair[0] <= 1, "{seen:?}");
    }
}

#[test]
fn the_caret_always_stays_in_the_field() {
    let text = "the quick brown fox jumps over the lazy dog";
    for caret in 0..=text.len() {
        let start = first_visible(text, caret, 0, 120, &w);
        assert!(start <= caret);
        assert!(
            w(&text[start..caret]) <= 120,
            "caret {caret}, start {start}"
        );
    }
}

#[test]
fn moving_the_caret_inside_the_visible_part_does_not_move_the_text() {
    let text = "abcdefghijklmnopqrstuvwxyz";
    let start = first_visible(text, text.len(), 0, 100, &w);
    assert_eq!(start, 16);
    // The caret walks left but stays inside the visible part: same start.
    for caret in (start..=text.len()).rev() {
        assert_eq!(
            first_visible(text, caret, start, 100, &w),
            start,
            "caret {caret}"
        );
    }
}

#[test]
fn the_caret_walking_off_the_left_edge_scrolls_back_to_it() {
    let text = "abcdefghijklmnopqrstuvwxyz";
    let start = first_visible(text, 26, 0, 100, &w);
    assert_eq!(first_visible(text, start - 1, start, 100, &w), start - 1);
    assert_eq!(first_visible(text, 0, start, 100, &w), 0);
}

#[test]
fn deleting_text_pulls_the_start_back_so_the_field_is_not_left_empty_on_the_left() {
    let long = "abcdefghijklmnopqrstuvwxyz";
    let start = first_visible(long, 26, 0, 100, &w);
    assert_eq!(start, 16);
    let short = "abcdefghijklm";
    assert_eq!(first_visible(short, 13, start, 100, &w), 3);
    assert_eq!(first_visible("abc", 3, start, 100, &w), 0);
}

#[test]
fn the_start_is_always_a_character_boundary() {
    let text = "\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}";
    for prev in 0..=text.len() {
        let start = first_visible(text, text.len(), prev, 50, &w);
        assert!(text.is_char_boundary(start), "prev {prev}");
    }
}

#[test]
fn initials_are_the_first_letters_of_the_first_and_last_word() {
    assert_eq!(initials("Ada Lovelace"), "AL");
    assert_eq!(initials("ada"), "A");
    assert_eq!(initials("Ada Augusta King"), "AK");
    assert_eq!(initials("  jean-luc   picard "), "JP");
    assert_eq!(initials(""), "?");
    assert_eq!(initials("   "), "?");
    assert_eq!(initials("\u{e9}mile zola"), "\u{c9}Z");
}
