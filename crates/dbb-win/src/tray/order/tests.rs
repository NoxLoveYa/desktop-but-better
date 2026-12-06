use super::*;

fn exe(path: &str, uid: u32) -> Identity {
    Identity::of(&IconKey::Id { hwnd: 1, uid }, uid, Some(path)).unwrap()
}

fn ranks(b: &OrderBook, ids: &[&Identity]) -> Vec<Option<usize>> {
    ids.iter().map(|i| b.rank(i)).collect()
}

#[test]
fn an_unknown_icon_goes_last_and_is_remembered() {
    let (a, b, c) = (
        exe("c:\\a.exe", 1),
        exe("c:\\b.exe", 1),
        exe("c:\\c.exe", 1),
    );
    let mut book = OrderBook::default();
    book.note(a.clone());
    book.note(b.clone());
    assert_eq!(ranks(&book, &[&a, &b, &c]), [Some(0), Some(1), None]);
    book.note(c.clone());
    assert_eq!(ranks(&book, &[&a, &b, &c]), [Some(0), Some(1), Some(2)]);
}

#[test]
fn a_remembered_icon_keeps_its_place_and_does_not_dirty_the_list() {
    let (a, b) = (exe("c:\\a.exe", 1), exe("c:\\b.exe", 1));
    let mut book = OrderBook::default();
    book.note(a.clone());
    book.note(b.clone());
    assert!(book.take_dirty().is_some());
    assert!(book.take_dirty().is_none(), "taking cleans the list");
    // The app starts again and adds later than the other one: same places, nothing to save.
    book.note(b.clone());
    book.note(a.clone());
    assert_eq!(ranks(&book, &[&a, &b]), [Some(0), Some(1)]);
    assert!(!book.is_dirty());
}

#[test]
fn guid_wins_over_path_and_a_window_or_process_never_matters() {
    let key = IconKey::Guid([7; 16]);
    let by_guid = |exe: Option<&str>, uid| Identity::of(&key, uid, exe);
    assert_eq!(by_guid(Some("c:\\a.exe"), 1), by_guid(Some("c:\\b.exe"), 2));
    assert_eq!(by_guid(None, 1), Some(Identity::Guid([7; 16])));

    // Without a GUID the identity is the path (any case) and the `uID`; the window handle in the key is not part of it.
    let id_of = |hwnd, uid, path: &str| Identity::of(&IconKey::Id { hwnd, uid }, uid, Some(path));
    assert_eq!(
        id_of(0x10, 3, "C:\\Apps\\App.EXE"),
        id_of(0x99, 3, "c:\\apps\\app.exe")
    );
    assert_ne!(
        id_of(0x10, 3, "c:\\apps\\app.exe"),
        id_of(0x10, 4, "c:\\apps\\app.exe")
    );
    assert_ne!(
        id_of(0x10, 3, "c:\\apps\\a.exe"),
        id_of(0x10, 3, "c:\\apps\\b.exe")
    );
    assert_eq!(
        Identity::of(&IconKey::Id { hwnd: 1, uid: 1 }, 1, None),
        None,
        "no GUID and no executable: not remembered"
    );
    assert_eq!(
        Identity::of(&IconKey::Id { hwnd: 1, uid: 1 }, 1, Some("")),
        None
    );
}

#[test]
fn the_list_is_bounded_and_the_least_recently_seen_leaves() {
    let ids: Vec<Identity> = (0..MAX_ENTRIES as u32)
        .map(|n| exe("c:\\app.exe", n))
        .collect();
    let mut book = OrderBook::default();
    for id in &ids {
        book.note(id.clone());
    }
    assert_eq!(book.len(), MAX_ENTRIES);
    // The first one is seen again: the second is now the least recent.
    book.note(ids[0].clone());
    let newcomer = exe("c:\\app.exe", 9999);
    book.note(newcomer.clone());
    assert_eq!(book.len(), MAX_ENTRIES);
    assert_eq!(book.rank(&ids[1]), None, "the least recently seen left");
    assert!(book.rank(&ids[0]).is_some());
    assert_eq!(book.rank(&newcomer), Some(MAX_ENTRIES - 1));
}

#[test]
fn a_list_past_the_bound_in_a_file_loses_the_least_recent() {
    let icons: Vec<Value> = (0..MAX_ENTRIES as u32 + 3)
        .map(|n| json!({ "exe": "c:\\app.exe", "uid": n, "seen": 1000 - u64::from(n) }))
        .collect();
    let text = json!({ "icons": icons }).to_string();
    let book = OrderBook::from_json(&text).unwrap();
    assert_eq!(book.len(), MAX_ENTRIES);
    assert_eq!(book.rank(&exe("c:\\app.exe", 0)), Some(0));
    assert_eq!(book.rank(&exe("c:\\app.exe", MAX_ENTRIES as u32 + 2)), None);
}

#[test]
fn only_the_first_entries_of_a_file_are_looked_at() {
    let mut icons: Vec<Value> = (0..MAX_PARSED).map(|_| json!(7)).collect();
    icons.push(json!({ "exe": "c:\\late.exe", "uid": 1 }));
    let book = OrderBook::from_json(&json!({ "icons": icons }).to_string()).unwrap();
    assert!(book.is_empty(), "the entry past the bound was not parsed");

    let mut icons: Vec<Value> = (0..MAX_PARSED - 1).map(|_| json!(7)).collect();
    icons.push(json!({ "exe": "c:\\last.exe", "uid": 1 }));
    let book = OrderBook::from_json(&json!({ "icons": icons }).to_string()).unwrap();
    assert_eq!(book.rank(&exe("c:\\last.exe", 1)), Some(0));
}

#[test]
fn a_file_of_repeats_gives_one_entry() {
    let icons: Vec<Value> = (0..MAX_PARSED)
        .map(|_| json!({ "exe": "c:\\same.exe", "uid": 1 }))
        .collect();
    let book = OrderBook::from_json(&json!({ "icons": icons }).to_string()).unwrap();
    assert_eq!(book.len(), 1);
}

#[test]
fn a_broken_file_is_an_error_and_a_bad_entry_is_skipped() {
    for text in ["", "{", "[]", "{}", "{\"icons\": 3}", "not json"] {
        assert!(OrderBook::from_json(text).is_err(), "{text:?}");
    }
    let text = r#"{"icons": [
        {"exe": "c:\\a.exe", "uid": 1},
        {"exe": "c:\\a.exe"},
        {"guid": "zz"},
        7,
        {"guid": "0102030405060708090a0b0c0d0e0f10"},
        {"exe": "C:\\A.exe", "uid": 1}
    ]}"#;
    let book = OrderBook::from_json(text).unwrap();
    assert_eq!(book.len(), 2, "bad entries skipped, the repeat dropped");
    assert_eq!(book.rank(&exe("c:\\a.exe", 1)), Some(0));
    assert_eq!(
        book.rank(&Identity::Guid([
            1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16
        ])),
        Some(1)
    );
    assert!(!book.is_dirty());
}

#[test]
fn save_and_load_round_trip() {
    let mut book = OrderBook::default();
    let ids = [
        Identity::Guid([0xab; 16]),
        exe("c:\\Program Files\\x y\\app.exe", 5),
        exe("c:\\z.exe", 0),
    ];
    for id in &ids {
        book.note(id.clone());
    }
    let text = book.take_dirty().unwrap();
    let mut back = OrderBook::from_json(&text).unwrap();
    assert!(!back.is_dirty());
    assert_eq!(
        ranks(&back, &ids.iter().collect::<Vec<_>>()),
        [Some(0), Some(1), Some(2)]
    );
    assert_eq!(back.to_json(), text, "the recency survives too");
    // The counter continues past the loaded one: a new icon is the most recent.
    let new = exe("c:\\new.exe", 1);
    back.note(new.clone());
    assert_eq!(back.rank(&new), Some(3));
}
