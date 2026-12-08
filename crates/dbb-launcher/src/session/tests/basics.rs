use super::*;
use crate::view::{FooterItem, Hint, Section};

#[test]
fn typing_note_puts_notepad_first_as_the_top_hit() {
    let mut s = session();
    type_text(&mut s, "note");
    let v = s.view();
    assert_eq!(v.rows[0].section, Section::TopHit);
    assert_eq!(v.rows[0].key, "app:notepad");
    assert_eq!(v.focus, Some(Focus::Row(0)));
    let o = press(&mut s, VK_RETURN);
    assert!(o.close);
    assert_eq!(
        o.intents,
        vec![
            Intent::Picked {
                query: "note".to_owned(),
                key: "app:notepad".to_owned()
            },
            Intent::Open {
                key: "app:notepad".to_owned(),
                launch: Target::AppsFolder("id.app:notepad".to_owned()),
            },
        ]
    );
}

#[test]
fn the_control_panel_item_is_found_by_name_word_and_keyword() {
    for query in ["device m", "manager", "devmgmt"] {
        let mut s = session();
        type_text(&mut s, query);
        assert!(keys(s.view()).contains(&"cpl:devmgmt"), "{query}");
        let row = s
            .view()
            .rows
            .iter()
            .find(|r| r.key == "cpl:devmgmt")
            .unwrap();
        assert_eq!(row.detail, "Control Panel", "{query}");
    }
}

#[test]
fn an_arithmetic_query_shows_the_calculator_row_first_and_enter_copies() {
    let mut s = session();
    type_text(&mut s, "2+3*4");
    let v = s.view();
    assert_eq!(v.rows[0].section, Section::Calc);
    assert_eq!(
        (v.rows[0].title.as_str(), v.rows[0].kind),
        ("14", Kind::Calc)
    );
    assert_eq!(
        v.focus,
        Some(Focus::Row(0)),
        "no top hit: the calculator row"
    );
    let o = press(&mut s, VK_RETURN);
    assert_eq!(
        o.intents,
        vec![Intent::Copy {
            text: "14".to_owned()
        }]
    );
    assert!(o.close);
}

#[test]
fn the_decimal_separator_is_the_users() {
    let mut s = session_with(
        base_entries(),
        Facts {
            decimal: ',',
            ..facts()
        },
    );
    type_text(&mut s, "1,5*2");
    assert_eq!(s.view().rows[0].title, "3");
    type_text(&mut s, "+0,25");
    assert_eq!(s.view().rows[0].title, "3,25");
}

#[test]
fn a_top_hit_is_selected_before_the_calculator_row() {
    let mut entries = base_entries();
    entries.push(app("app:planner", "2+3*4 Planner", None));
    let mut s = session_with(entries, facts());
    type_text(&mut s, "2+3*4");
    let v = s.view();
    assert_eq!(
        v.rows[0].section,
        Section::Calc,
        "the calculator row is shown first"
    );
    assert_eq!(v.rows[1].section, Section::TopHit);
    assert_eq!(v.focus, Some(Focus::Row(1)));
    let o = press(&mut s, VK_RETURN);
    assert!(
        matches!(&o.intents[..], [Intent::Picked { .. }, Intent::Open { key, .. }] if key == "app:planner")
    );
}

#[test]
fn enter_on_notepad_2_opens_the_top_hit_not_a_calculation() {
    let mut s = session();
    type_text(&mut s, "notepad 2");
    assert_eq!(s.view().rows[0].section, Section::TopHit);
    assert_eq!(s.view().rows[0].key, "app:notepad2");
    assert!(keys(s.view()).iter().all(|k| *k != "calc"));
    let o = press(&mut s, VK_RETURN);
    assert!(matches!(o.intents.last(), Some(Intent::Open { key, .. }) if key == "app:notepad2"));
}

#[test]
fn esc_clears_the_query_then_closes() {
    let mut s = session();
    type_text(&mut s, "note");
    let o = press(&mut s, VK_ESCAPE);
    assert!(!o.close && o.redraw);
    assert!(s.view().query.is_empty() && s.view().rows.is_empty());
    assert!(press(&mut s, VK_ESCAPE).close);
}

#[test]
fn tab_walks_the_footer_and_enter_on_windows_start_hands_over() {
    let mut s = session();
    let order: Vec<_> = (0..3)
        .map(|_| {
            press(&mut s, VK_TAB);
            s.view().focus
        })
        .collect();
    assert_eq!(
        order,
        [
            Some(Focus::Footer(FooterItem::Account)),
            Some(Focus::Footer(FooterItem::WindowsStart)),
            Some(Focus::Footer(FooterItem::Power)),
        ]
    );
    s.key(VK_TAB, false, true, false, T0);
    let o = press(&mut s, VK_RETURN);
    assert_eq!(o.intents, vec![Intent::WindowsStart]);
    assert!(o.close);
}

#[test]
fn left_right_home_end_edit_the_caret_in_a_query() {
    let mut s = session();
    type_text(&mut s, "note");
    press(&mut s, VK_LEFT);
    assert_eq!(s.view().caret, 3);
    s.key(VK_HOME, false, true, false, T0);
    assert_eq!((s.view().caret, s.view().anchor), (0, 3), "Shift extends");
    press(&mut s, VK_END);
    assert_eq!(s.view().caret, 4);
    assert_eq!(
        s.view().focus,
        Some(Focus::Row(0)),
        "the row stays selected"
    );
}

#[test]
fn backspace_and_decomposed_text_fold_like_the_catalog() {
    let mut s = session();
    type_text(&mut s, "caf");
    s.text("\u{e9}", &decompose, T0);
    assert_eq!(s.view().query, "caf\u{e9}");
    assert_eq!(
        s.view().rows[0].key,
        "app:cafe",
        "an accent does not matter"
    );
    s.text("x", &decompose, T0);
    press(&mut s, VK_BACK);
    assert_eq!(
        s.view().rows[0].key,
        "app:cafe",
        "the decomposition survives an edit"
    );
}

#[test]
fn a_whitespace_query_finds_nothing_and_enter_does_nothing() {
    let mut s = session();
    type_text(&mut s, "  ");
    assert!(s.view().rows.is_empty());
    let o = press(&mut s, VK_RETURN);
    assert!(o.intents.is_empty() && !o.close);
}

#[test]
fn a_paste_turns_line_breaks_into_spaces() {
    let mut s = session();
    s.text("a\r\nb", &decompose, T0);
    assert_eq!(s.view().query, "a b");
}

#[test]
fn a_paste_that_decomposes_to_other_clusters_still_leaves_the_next_typing_findable() {
    // Hangul decomposes to two jamo and "e" plus a mark stays two characters: the old count alignment of the
    // decomposed text against the raw text failed on exactly this paste.
    let mut s = session();
    s.text("\u{ac00}e\u{301}", &decompose, T0);
    s.key(VK_A, true, false, false, T0);
    type_text(&mut s, "notepad");
    assert_eq!(s.view().query, "notepad");
    assert_eq!(s.view().rows[0].key, "app:notepad");
    let mut s = session();
    s.text("\u{ac00}e\u{301}", &decompose, T0);
    assert_eq!(s.view().query, "\u{ac00}e\u{301}");
    press(&mut s, VK_ESCAPE);
    type_text(&mut s, "notepad");
    assert_eq!(s.view().rows[0].key, "app:notepad");
}

#[test]
fn a_pasted_hangul_word_folds_like_the_catalogs_decomposed_name() {
    let mut hangul = app("app:hangul", "\u{ac00}\u{b098}", None);
    hangul.folded = fold("\u{1100}\u{1161}\u{1102}\u{1161}");
    let mut entries = base_entries();
    entries.push(hangul);
    let mut s = session_with(entries, facts());
    s.text("\u{ac00}\u{b098}", &decompose, T0);
    assert_eq!(s.view().rows[0].key, "app:hangul", "{:?}", keys(s.view()));
    let mut s = session();
    s.text("caf\u{e9}", &decompose, T0);
    assert_eq!(
        s.view().rows[0].key,
        "app:cafe",
        "a pasted accent folds too"
    );
}

#[test]
fn ctrl_x_with_nothing_selected_does_nothing() {
    let mut s = session();
    type_text(&mut s, "note");
    let o = s.key(VK_X, true, false, false, T0);
    assert!(o.intents.is_empty() && !o.redraw);
    assert_eq!(s.view().query, "note", "no character is cut");
}

#[test]
fn ctrl_a_c_x_select_copy_and_cut_the_query() {
    let mut s = session();
    type_text(&mut s, "note");
    s.key(VK_A, true, false, false, T0);
    assert_eq!((s.view().anchor, s.view().caret), (0, 4));
    let o = s.key(VK_C, true, false, false, T0);
    assert_eq!(
        o.intents,
        vec![Intent::Copy {
            text: "note".to_owned()
        }]
    );
    assert!(!o.close);
    let o = s.key(VK_X, true, false, false, T0);
    assert_eq!(o.intents.len(), 1);
    assert!(s.view().query.is_empty());
}

#[test]
fn hints_name_the_empty_loading_and_no_result_states() {
    let mut s = session();
    assert_eq!(s.view().hint, Some(Hint::NoPins));
    s.set_pins(vec![tile("app:notepad")]);
    assert_eq!(s.view().hint, None);
    type_text(&mut s, "zzzz");
    assert_eq!(s.view().hint, None, "the files are still on their way");
    s.set_facts(Facts {
        file_search: false,
        ..facts()
    });
    assert_eq!(s.view().hint, Some(Hint::NoResults));
    s.set_facts(Facts {
        file_search: false,
        apps_loaded: false,
        ..facts()
    });
    assert_eq!(s.view().hint, Some(Hint::LoadingApps));
}

#[test]
fn the_empty_state_lists_five_recent_files_and_the_pins() {
    let recent: Vec<Doc> = (0..8)
        .map(|i| doc(&format!("C:\\docs\\f{i}.txt")))
        .collect();
    let mut s = Session::new(
        catalog(),
        vec![tile("app:notepad")],
        recent,
        String::new(),
        facts(),
    );
    let v = s.view();
    assert_eq!((v.rows.len(), v.tiles.len()), (5, 1));
    assert_eq!(v.rows[0].section, Section::Recent);
    press(&mut s, VK_DOWN);
    assert_eq!(s.view().focus, Some(Focus::Tile(0)));
    press(&mut s, VK_DOWN);
    assert_eq!(s.view().focus, Some(Focus::Row(0)));
    let o = press(&mut s, VK_RETURN);
    assert!(
        matches!(&o.intents[..], [Intent::Open { launch: Target::Path(p), .. }] if p == "C:\\docs\\f0.txt")
    );
    assert!(o
        .intents
        .iter()
        .all(|i| !matches!(i, Intent::Picked { .. })));
}

#[test]
fn recent_files_off_leaves_the_section_out() {
    let s = Session::new(
        catalog(),
        Vec::new(),
        vec![doc("C:\\a.txt")],
        String::new(),
        Facts {
            recent: false,
            ..facts()
        },
    );
    assert!(s.view().rows.is_empty());
}

#[test]
fn a_pin_opens_and_is_picked_without_a_query() {
    let mut s = Session::new(
        catalog(),
        vec![tile("app:notepad")],
        Vec::new(),
        String::new(),
        facts(),
    );
    press(&mut s, VK_DOWN);
    let o = press(&mut s, VK_RETURN);
    assert_eq!(
        o.intents[0],
        Intent::Picked {
            query: String::new(),
            key: "app:notepad".to_owned()
        }
    );
    assert!(o.close);
}

#[test]
fn hover_moves_the_selection_and_the_field_does_not() {
    let mut s = session();
    type_text(&mut s, "note");
    s.hover(Some(Focus::Row(1)));
    assert_eq!(s.view().focus, Some(Focus::Row(1)));
    s.hover(Some(Focus::Field));
    s.hover(None);
    s.hover(Some(Focus::Row(99)));
    assert_eq!(s.view().focus, Some(Focus::Row(1)));
    assert_eq!(
        s.hover(Some(Focus::Row(1))),
        Outcome::default(),
        "the mouse resting on the selection changes nothing"
    );
}

#[test]
fn a_click_opens_the_row() {
    let mut s = session();
    type_text(&mut s, "display");
    let o = s.click(Focus::Row(0), false, T0);
    assert!(o.close);
    assert!(matches!(
        o.intents.last(),
        Some(Intent::Open {
            launch: Target::Uri(_),
            ..
        })
    ));
}
