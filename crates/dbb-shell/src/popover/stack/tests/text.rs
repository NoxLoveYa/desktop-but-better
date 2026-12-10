use super::super::paint::{fallback_icon, footer_of, more_text, split_name, Fallback};
use super::*;

#[test]
fn more_text_counts_what_the_grid_leaves_out() {
    assert_eq!(more_text(20, Some(32)).as_deref(), Some("12 more"));
    assert_eq!(more_text(20, Some(21)).as_deref(), Some("1 more"));
    assert_eq!(more_text(20, Some(20)), None);
    assert_eq!(more_text(20, Some(3)), None);
    assert_eq!(more_text(20, None), None);
    assert_eq!(more_text(0, Some(4)).as_deref(), Some("4 more"));
}

/// Seven pixels a character.
fn seven(s: &str) -> i32 {
    s.chars().count() as i32 * 7
}

#[test]
fn a_name_that_fits_is_one_line() {
    assert_eq!(split_name("photo.jpg", 100, &seven), ["photo.jpg", ""]);
    assert_eq!(split_name("", 100, &seven), ["", ""]);
}

#[test]
fn a_long_name_breaks_after_a_separator_past_the_middle() {
    // Twelve characters fit: "very_long_re"; the last separator is the second underscore.
    assert_eq!(
        split_name("very_long_report_final_v2.pdf", 84, &seven),
        ["very_long_", "report_final_v2.pdf"]
    );
}

#[test]
fn a_separator_early_in_the_line_is_not_a_break() {
    // "my holiday": the space is at the third character, not past the middle of the ten that fit.
    assert_eq!(
        split_name("my holiday photo.jpg", 70, &seven),
        ["my holiday", "photo.jpg"]
    );
}

#[test]
fn a_name_without_separators_breaks_where_the_line_is_full() {
    assert_eq!(
        split_name("abcdefghijklmnopqrstuvwxyz", 70, &seven),
        ["abcdefghij", "klmnopqrstuvwxyz"]
    );
}

#[test]
fn a_box_too_narrow_for_a_character_still_moves_on() {
    assert_eq!(split_name("abc", 3, &seven), ["a", "bc"]);
}

#[test]
fn the_break_never_splits_a_character() {
    let [a, b] = split_name("日本語のファイル名前です", 35, &seven);
    assert_eq!(a.chars().count(), 5);
    assert_eq!(format!("{a}{b}"), "日本語のファイル名前です");
}

#[test]
fn the_footer_texts_follow_the_contents() {
    let m = |s: &str| fixed_measure(s, &TextStyle::regular(13)).0;
    let some = footer_of(&listed(20, Some(32)), 20, fixed_measure, 96).unwrap();
    assert_eq!(some.link, m("Open in Explorer"));
    assert_eq!(some.more, m("12 more"));
    let none = footer_of(&listed(3, Some(3)), 3, fixed_measure, 96).unwrap();
    assert_eq!(none.more, 0);
    assert!(footer_of(&Contents::Pending, 0, fixed_measure, 96).is_some());
    assert!(footer_of(&listed(0, None), 0, fixed_measure, 96).is_some());
    assert!(footer_of(&Contents::Unavailable, 0, fixed_measure, 96).is_none());
}

#[test]
fn the_names_are_split_to_the_width_of_the_name_box() {
    let long = Entry {
        name: "a_very_long_download_name_that_goes_on.tar.gz".to_owned(),
        ..entry(0)
    };
    let s = stack_of(
        Contents::Listed(Listing {
            entries: vec![entry(1), long],
            total: None,
        }),
        96,
    );
    assert_eq!(s.names[0], ["file1.txt".to_owned(), String::new()]);
    assert!(!s.names[1][1].is_empty(), "a long name takes two lines");
}

#[test]
fn a_folder_without_a_thumbnail_gets_the_generic_folder_icon_never_a_blank_cell() {
    // A cloud folder has no cached thumbnail; with or without a dotted name it is still a folder.
    assert_eq!(fallback_icon(true, None), Fallback::Folder);
    assert_eq!(fallback_icon(true, Some("d")), Fallback::Folder);
}

#[test]
fn a_file_without_a_thumbnail_gets_its_type_icon_and_one_without_an_extension_none() {
    assert_eq!(fallback_icon(false, Some("docx")), Fallback::Type("docx"));
    assert_eq!(fallback_icon(false, None), Fallback::Blank);
}
