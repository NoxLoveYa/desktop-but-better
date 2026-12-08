//! Rows that arrive while the user waits: the selection and the arming stay on their row.

use super::*;
use crate::view::{Hint, Section};

#[test]
fn a_catalog_arriving_during_a_query_keeps_the_query_and_the_selection() {
    let mut s = session_with(actions::entries(), facts());
    type_text(&mut s, "note");
    assert!(s.view().rows.is_empty());
    let o = s.set_catalog(catalog());
    assert!(o.redraw);
    assert_eq!(s.view().query, "note");
    assert_eq!(s.view().rows[0].key, "app:notepad");
    assert_eq!(
        s.view().focus,
        Some(Focus::Row(0)),
        "an unmoved selection takes the top hit"
    );
}

#[test]
fn late_rows_keep_a_moved_selection_on_its_row() {
    let mut s = session();
    type_text(&mut s, "note");
    press(&mut s, VK_DOWN);
    assert_eq!(s.view().rows[1].key, "app:notepad2");
    let mut entries = base_entries();
    entries.push(app("app:note", "Note", None));
    let o = s.set_catalog(catalog_of(entries));
    assert!(o.redraw);
    let v = s.view();
    let Some(Focus::Row(i)) = v.focus else {
        panic!("{:?}", v.focus)
    };
    assert_eq!(v.rows[i].key, "app:notepad2", "{:?}", keys(v));
    assert_ne!(i, 1, "a row arrived above it");
}

#[test]
fn late_rows_keep_the_arming() {
    let mut s = session();
    type_text(&mut s, "restart");
    press_at(&mut s, VK_RETURN, T0);
    assert!(s.view().rows[0].armed);
    let mut entries = base_entries();
    entries.push(app("app:restart", "Restart", None));
    s.set_catalog(catalog_of(entries));
    let v = s.view();
    assert_eq!(v.rows[0].section, Section::TopHit);
    assert_eq!(
        v.rows[0].key, "app:restart",
        "a new top hit above the armed row"
    );
    let armed = v.rows.iter().position(|r| r.armed).expect("still armed");
    assert_eq!(v.rows[armed].key, "act:restart");
    assert_eq!(v.focus, Some(Focus::Row(armed)));
    let o = press_at(&mut s, VK_RETURN, T0 + 700);
    assert_eq!(
        o.intents,
        vec![power_intent(Power::Restart)],
        "the second Enter acts on the same row"
    );
}

#[test]
fn files_arriving_below_do_not_move_the_selection() {
    let mut s = session();
    type_at(&mut s, "note", 1_000);
    press(&mut s, VK_DOWN);
    let o = s.timer(1_200);
    let Some(Intent::FileQuery { generation, .. }) = o.intents.first().cloned() else {
        panic!("no request")
    };
    s.set_files(generation, vec![doc("C:\\notes.txt")]);
    assert_eq!(s.view().focus, Some(Focus::Row(1)));
    assert_eq!(s.view().rows.last().unwrap().section, Section::Files);
}

#[test]
fn the_apps_list_arriving_clears_the_loading_hint() {
    let mut s = session_with(
        actions::entries(),
        Facts {
            apps_loaded: false,
            ..facts()
        },
    );
    type_text(&mut s, "note");
    assert_eq!(s.view().hint, Some(Hint::LoadingApps));
    s.set_facts(facts());
    s.set_catalog(catalog());
    assert_eq!(s.view().hint, None);
}

#[test]
fn recent_and_pins_arriving_in_the_empty_state_keep_the_selection() {
    let mut s = session();
    press(&mut s, VK_TAB);
    let before = s.view().focus;
    s.set_recent(vec![doc("C:\\a.txt")]);
    s.set_pins(vec![tile("app:notepad")]);
    assert_eq!(s.view().tiles.len(), 1);
    assert_eq!(s.view().rows.len(), 1);
    assert_eq!(before, s.view().focus, "the footer item stays selected");
}

#[test]
fn move_pin_reorders_at_once_and_asks_the_shell() {
    let mut s = Session::new(
        catalog(),
        vec![tile("a"), tile("b"), tile("c")],
        Vec::new(),
        String::new(),
        facts(),
    );
    let o = s.move_pin(0, 2);
    assert_eq!(o.intents, vec![Intent::MovePin { from: 0, to: 2 }]);
    let names: Vec<_> = s.view().tiles.iter().map(|t| t.key.as_str()).collect();
    assert_eq!(names, ["b", "c", "a"]);
    assert_eq!(s.view().focus, Some(Focus::Tile(2)));
    assert!(s.move_pin(1, 1).intents.is_empty() && s.move_pin(0, 9).intents.is_empty());
}

#[test]
fn a_selection_scrolls_into_view_and_the_wheel_scrolls_the_list() {
    let mut s = session_with(
        (0..14)
            .map(|i| app(&format!("app:a{i:02}"), &format!("App {i:02}"), None))
            .collect(),
        facts(),
    );
    s.set_viewport(crate::layout::RectI::new(0, 0, 800, 330), 96);
    type_text(&mut s, "app");
    assert_eq!(s.view().first_row, 0);
    for _ in 0..5 {
        press(&mut s, VK_DOWN);
    }
    let Some(Focus::Row(i)) = s.view().focus else {
        panic!("no row")
    };
    assert!(
        s.view().first_row > 0 && s.view().first_row <= i,
        "{} {i}",
        s.view().first_row
    );
    s.scroll(-10);
    assert_eq!(s.view().first_row, 0);
    s.scroll(1);
    assert_eq!(s.view().first_row, 1);
    assert_eq!(
        s.view().focus,
        Some(Focus::Row(i)),
        "the wheel leaves the selection"
    );
}
