use super::*;

fn field(text: &str) -> Field {
    let mut f = Field::default();
    f.insert(text);
    f
}

const LEFT: EditKey = EditKey::Left {
    word: false,
    extend: false,
};
const RIGHT: EditKey = EditKey::Right {
    word: false,
    extend: false,
};
const WORD_LEFT: EditKey = EditKey::Left {
    word: true,
    extend: false,
};
const WORD_RIGHT: EditKey = EditKey::Right {
    word: true,
    extend: false,
};
const BACKSPACE: EditKey = EditKey::Backspace { word: false };
const DELETE: EditKey = EditKey::Delete { word: false };

#[test]
fn insert_moves_caret_after_the_text() {
    let mut f = field("ab");
    assert_eq!((f.text(), f.caret(), f.anchor()), ("ab", 2, 2));
    f.key(LEFT);
    f.insert("X");
    assert_eq!((f.text(), f.caret(), f.anchor()), ("aXb", 2, 2));
}

#[test]
fn insert_ignores_control_characters() {
    let mut f = field("a");
    f.insert("\r\u{8}\t\n");
    assert_eq!(f.text(), "a");
}

#[test]
fn backspace_and_delete_remove_one_char() {
    let mut f = field("abc");
    f.key(LEFT);
    assert!(f.key(BACKSPACE));
    assert_eq!((f.text(), f.caret()), ("ac", 1));
    assert!(f.key(DELETE));
    assert_eq!((f.text(), f.caret()), ("a", 1));
    assert!(!f.key(DELETE), "nothing to delete at the end");
    f.key(EditKey::Home { extend: false });
    assert!(!f.key(BACKSPACE), "nothing to delete at the start");
    assert_eq!(f.text(), "a");
}

#[test]
fn key_reports_no_change_when_the_caret_cannot_move() {
    let mut f = field("ab");
    assert!(!f.key(RIGHT));
    assert!(f.key(LEFT));
    f.key(EditKey::Home { extend: false });
    assert!(!f.key(LEFT));
    assert!(!f.key(EditKey::Home { extend: false }));
}

#[test]
fn home_and_end() {
    let mut f = field("hello");
    f.key(EditKey::Home { extend: false });
    assert_eq!(f.caret(), 0);
    f.key(EditKey::End { extend: false });
    assert_eq!(f.caret(), 5);
}

#[test]
fn word_moves() {
    let mut f = field("foo bar  baz");
    f.key(WORD_LEFT);
    assert_eq!(f.caret(), 9, "start of baz");
    f.key(WORD_LEFT);
    assert_eq!(f.caret(), 4, "start of bar");
    f.key(WORD_LEFT);
    assert_eq!(f.caret(), 0);
    f.key(WORD_RIGHT);
    assert_eq!(f.caret(), 4, "start of the next word");
    f.key(WORD_RIGHT);
    assert_eq!(f.caret(), 9);
    f.key(WORD_RIGHT);
    assert_eq!(f.caret(), 12);
}

#[test]
fn word_moves_treat_punctuation_as_its_own_run() {
    let mut f = field("a.b");
    f.key(WORD_LEFT);
    assert_eq!(f.caret(), 2);
    f.key(WORD_LEFT);
    assert_eq!(f.caret(), 1);
    f.key(WORD_LEFT);
    assert_eq!(f.caret(), 0);
}

#[test]
fn word_move_from_trailing_spaces_skips_them() {
    let mut f = field("ab   ");
    f.key(WORD_LEFT);
    assert_eq!(f.caret(), 0);
}

#[test]
fn ctrl_backspace_and_ctrl_delete_remove_a_word() {
    let mut f = field("foo bar baz");
    assert!(f.key(EditKey::Backspace { word: true }));
    assert_eq!(f.text(), "foo bar ");
    assert!(f.key(EditKey::Backspace { word: true }));
    assert_eq!(f.text(), "foo ");
    f.key(EditKey::Home { extend: false });
    assert!(f.key(EditKey::Delete { word: true }));
    assert_eq!(f.text(), "");
}

#[test]
fn shift_extends_the_selection() {
    let mut f = field("hello world");
    f.key(EditKey::Left {
        word: true,
        extend: true,
    });
    assert_eq!((f.caret(), f.anchor(), f.selected()), (6, 11, "world"));
    f.key(EditKey::Home { extend: true });
    assert_eq!(
        (f.caret(), f.anchor(), f.selected()),
        (0, 11, "hello world")
    );
}

#[test]
fn plain_arrow_collapses_a_selection_to_its_edge() {
    let mut f = field("abcd");
    f.key(EditKey::Left {
        word: false,
        extend: true,
    });
    f.key(EditKey::Left {
        word: false,
        extend: true,
    });
    assert_eq!(f.selected(), "cd");
    f.key(RIGHT);
    assert_eq!((f.caret(), f.anchor()), (4, 4));
    f.key(EditKey::Left {
        word: false,
        extend: true,
    });
    f.key(LEFT);
    assert_eq!((f.caret(), f.anchor()), (3, 3));
}

#[test]
fn select_all_then_type_replaces() {
    let mut f = field("old query");
    f.select_all();
    assert_eq!((f.selected(), f.anchor(), f.caret()), ("old query", 0, 9));
    f.insert("new");
    assert_eq!((f.text(), f.caret(), f.anchor()), ("new", 3, 3));
}

#[test]
fn select_all_then_backspace_clears() {
    let mut f = field("abc");
    f.select_all();
    assert!(f.key(BACKSPACE));
    assert_eq!(f.text(), "");
}

#[test]
fn selected_is_empty_without_selection() {
    assert_eq!(field("abc").selected(), "");
}

#[test]
fn clear_empties_everything() {
    let mut f = field("abc");
    f.select_all();
    f.clear();
    assert_eq!((f.text(), f.caret(), f.anchor()), ("", 0, 0));
    assert!(f.is_empty());
}

#[test]
fn caret_counts_utf16_units() {
    let mut f = field("a😀b");
    assert_eq!(f.caret(), 4, "the emoji is two units");
    f.key(LEFT);
    assert_eq!(f.caret(), 3);
    f.key(LEFT);
    assert_eq!(f.caret(), 1, "one step over the whole pair");
    f.key(LEFT);
    assert_eq!(f.caret(), 0);
}

#[test]
fn surrogate_pairs_are_never_split() {
    let mut f = field("😀😀");
    f.key(BACKSPACE);
    assert_eq!(f.text(), "😀");
    f.key(EditKey::Home { extend: false });
    f.key(DELETE);
    assert_eq!(f.text(), "");

    let mut f = field("x😀");
    f.key(EditKey::Left {
        word: false,
        extend: true,
    });
    assert_eq!((f.selected(), f.anchor(), f.caret()), ("😀", 3, 1));
}

#[test]
fn paste_turns_line_breaks_into_spaces() {
    let mut f = Field::default();
    f.paste("one\r\ntwo\nthree\rfour\tfive\u{7}");
    assert_eq!(f.text(), "one two three four five");
}

#[test]
fn paste_is_cut_at_256_chars() {
    let mut f = Field::default();
    f.paste(&"é".repeat(300));
    assert_eq!(f.text().chars().count(), PASTE_MAX_CHARS);
    assert_eq!(f.caret(), PASTE_MAX_CHARS);

    let mut f = Field::default();
    f.paste(&"😀".repeat(300));
    assert_eq!(f.text().chars().count(), PASTE_MAX_CHARS);
    assert_eq!(f.caret(), PASTE_MAX_CHARS * 2, "pairs stay whole");
}

#[test]
fn the_field_never_holds_more_than_256_chars_in_total() {
    let mut f = field(&"a".repeat(250));
    f.paste(&"é".repeat(20));
    assert_eq!(f.text().chars().count(), TEXT_MAX_CHARS);
    assert!(
        f.text().ends_with("aéééééé"),
        "the paste is cut, not the old text"
    );
    assert_eq!(f.caret(), TEXT_MAX_CHARS);
    f.insert("zz");
    assert_eq!(
        f.text().chars().count(),
        TEXT_MAX_CHARS,
        "typing at the cap adds nothing"
    );

    let mut f = field(&"😀".repeat(255));
    f.insert("😀😀");
    assert_eq!(f.text().chars().count(), TEXT_MAX_CHARS);
    assert_eq!(f.caret(), TEXT_MAX_CHARS * 2, "pairs stay whole");

    // A selection makes room for as many characters as it holds.
    let mut f = field(&"a".repeat(256));
    f.key(EditKey::Home { extend: false });
    f.key(EditKey::Right {
        word: false,
        extend: true,
    });
    f.key(EditKey::Right {
        word: false,
        extend: true,
    });
    f.insert("xyz");
    assert_eq!(f.text().chars().count(), TEXT_MAX_CHARS);
    assert!(f.text().starts_with("xy"));
}

#[test]
fn paste_replaces_the_selection() {
    let mut f = field("abc");
    f.select_all();
    f.paste("x\ny");
    assert_eq!(f.text(), "x y");
}

#[test]
fn every_key_keeps_the_caret_on_a_char_boundary() {
    let keys = [
        LEFT,
        RIGHT,
        WORD_LEFT,
        WORD_RIGHT,
        BACKSPACE,
        DELETE,
        EditKey::Backspace { word: true },
        EditKey::Delete { word: true },
        EditKey::Home { extend: true },
        EditKey::End { extend: true },
        EditKey::Left {
            word: true,
            extend: true,
        },
        EditKey::Right {
            word: false,
            extend: true,
        },
    ];
    let mut seed = 0x2545_f491_u32;
    let mut f = field("héllo 😀 wörld ñ😀😀 a.b");
    for _ in 0..2000 {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        match (seed >> 16) % 14 {
            n @ 0..=11 => {
                f.key(keys[n as usize]);
            }
            12 => f.insert("é😀 x"),
            _ => f.select_all(),
        }
        assert!(f.text().is_char_boundary(f.caret) && f.text().is_char_boundary(f.anchor));
        assert!(f.caret() <= f.text().encode_utf16().count());
    }
}
