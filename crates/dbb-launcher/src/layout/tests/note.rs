//! The note line of the command modes (section 3.6): above the rows or below them, 24 px, never a hit target.

use super::*;
use crate::view::Note;

const DPI: u32 = 96;

fn with_note(mut v: View, note: Note) -> View {
    v.note = Some(note);
    v
}

#[test]
fn a_mode_note_is_the_first_block_above_the_rows() {
    let v = with_note(query_view(2), Note::Run);
    let g = layout(&v, WORK, DPI);
    let note = g.note_rect().expect("the note");
    assert_eq!(note.height(), s(NOTE_H, DPI));
    let first = g.row_rect(0).expect("row 0");
    assert_eq!(note.bottom, first.top, "directly above the first row");
    assert_eq!(note.top, g.field().bottom);
    assert_eq!(g.hit(note.left + 5, note.top + 5), None, "not a target");
    let plain = layout(&query_view(2), WORK, DPI);
    assert_eq!(
        g.glass().height() - plain.glass().height(),
        s(NOTE_H, DPI),
        "the glass grows by the note"
    );
}

#[test]
fn the_prefix_list_and_the_kill_word_sit_below_the_rows() {
    for note in [Note::Prefixes, Note::KillWord] {
        let v = with_note(empty_view(0, 3), note.clone());
        let g = layout(&v, WORK, DPI);
        let n = g.note_rect().expect("the note");
        let last = g.row_rect(2).expect("last row");
        assert_eq!(n.top, last.bottom, "{note:?} directly under the rows");
    }
}

#[test]
fn no_note_gives_no_rectangle_and_a_menu_hides_it() {
    assert_eq!(layout(&query_view(2), WORK, DPI).note_rect(), None);
    let v = with_note(menu_view(2), Note::Run);
    assert_eq!(layout(&v, WORK, DPI).note_rect(), None);
}

#[test]
fn a_note_over_no_rows_still_shows() {
    let v = View {
        query: ">".into(),
        note: Some(Note::Run),
        ..View::default()
    };
    let g = layout(&v, WORK, DPI);
    assert!(g.note_rect().is_some() && g.rows_visible() == 0);
}
