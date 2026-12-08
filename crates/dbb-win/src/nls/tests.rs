use super::decompose;

#[test]
fn cafe_ends_with_a_combining_acute() {
    let d = decompose("Café");
    assert!(d.ends_with('\u{301}'), "{d:?}");
    assert_eq!(d, "Cafe\u{301}");
}

#[test]
fn ascii_and_empty_pass_through() {
    assert_eq!(decompose(""), "");
    assert_eq!(
        decompose("Visual Studio Code 2022"),
        "Visual Studio Code 2022"
    );
}

#[test]
fn several_accents_split() {
    assert_eq!(decompose("Ärger Ñandú"), "A\u{308}rger N\u{303}andu\u{301}");
}

#[test]
fn compatibility_forms_are_not_touched() {
    // Form D is canonical only: the fi ligature and the full-width letter stay.
    assert_eq!(decompose("\u{FB01}"), "\u{FB01}");
    assert_eq!(decompose("\u{FF21}"), "\u{FF21}");
}

#[test]
fn singleton_and_hangul_decompose() {
    // U+212B (Angstrom sign) is canonically A + ring above; a Hangul syllable becomes its jamo.
    assert_eq!(decompose("\u{212B}"), "A\u{30A}");
    assert_eq!(decompose("\u{AC00}"), "\u{1100}\u{1161}");
}

#[test]
fn decomposing_twice_changes_nothing() {
    let once = decompose("Éléphant à Zürich");
    assert_eq!(decompose(&once), once);
}

#[test]
fn text_outside_the_bmp_survives() {
    assert_eq!(decompose("𝒜é"), "𝒜e\u{301}");
}

#[test]
fn long_text_grows_the_buffer_if_needed() {
    let src = "é".repeat(5_000);
    let d = decompose(&src);
    assert_eq!(d.chars().count(), 10_000);
    assert!(d.ends_with('\u{301}'));
}
