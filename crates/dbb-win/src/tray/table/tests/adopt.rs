//! An icon whose `NIM_ADD` went to explorer reaches us by its `NIM_MODIFY` and is adopted.

use super::*;

const CALLER: u32 = 4242;

fn modify(f: impl FnOnce(&mut Spec)) -> Packet {
    packet(NIM_MODIFY, |s| {
        s.flags = NIF_MESSAGE | NIF_ICON;
        f(s);
    })
}

#[test]
fn a_modify_that_can_show_and_call_back_from_a_live_owner_is_taken_as_an_add() {
    let mut t = IconTable::default();
    let m = modify(|s| s.tip = "x".into());
    assert_eq!(t.apply_from(&m, CALLER, &|_| true), Outcome::Added);
    let icon = t.get(&key_of(&m.nid)).unwrap();
    assert_eq!(
        (icon.callback_msg, icon.hicon, icon.owner_pid, icon.version),
        (0x401, 0x30ABC, CALLER, 0)
    );
    assert_eq!(t.len(), 1);
    // The next update is an ordinary modify.
    assert_eq!(t.apply_from(&m, CALLER, &|_| true), Outcome::Modified);
    assert_eq!(t.len(), 1);
}

#[test]
fn a_modify_without_what_a_click_needs_stays_unknown() {
    let mut t = IconTable::default();
    let apply = |t: &mut IconTable, p: &Packet, caller| t.apply_from(p, caller, &|_| true);
    let tip_only = packet(NIM_MODIFY, |s| s.flags = NIF_TIP);
    assert_eq!(apply(&mut t, &tip_only, CALLER), Outcome::UnknownIcon);
    let no_icon = packet(NIM_MODIFY, |s| s.flags = NIF_MESSAGE);
    assert_eq!(apply(&mut t, &no_icon, CALLER), Outcome::UnknownIcon);
    let no_picture = modify(|s| s.hicon = 0);
    assert_eq!(apply(&mut t, &no_picture, CALLER), Outcome::UnknownIcon);
    let no_callback = modify(|s| s.callback_msg = 0);
    assert_eq!(apply(&mut t, &no_callback, CALLER), Outcome::UnknownIcon);
    let no_window = modify(|s| s.hwnd = 0);
    assert_eq!(apply(&mut t, &no_window, CALLER), Outcome::UnknownIcon);
    assert_eq!(
        apply(&mut t, &modify(|_| {}), 0),
        Outcome::UnknownIcon,
        "a caller whose process we cannot read"
    );
    assert!(t.is_empty());
}

#[test]
fn an_adopted_guid_icon_keeps_the_cross_process_rule() {
    let mut t = IconTable::default();
    let guid = |s: &mut Spec| {
        s.flags |= NIF_GUID;
        s.guid = [9; 16];
    };
    let m = modify(guid);
    assert_eq!(t.apply_from(&m, CALLER, &|_| true), Outcome::Added);
    // Another program names the same GUID from a window of its own: refused while the owner lives.
    let other = modify(|s| {
        guid(s);
        s.hwnd = 0x777;
    });
    assert_eq!(
        t.apply_from(&other, CALLER + 1, &|_| true),
        Outcome::Refused
    );
    assert_eq!(t.get(&key_of(&m.nid)).unwrap().owner_pid, CALLER);
}

#[test]
fn a_version_set_for_an_unknown_icon_comes_along_when_the_same_process_modifies_it() {
    let mut t = IconTable::default();
    let set = packet(NIM_SETVERSION, |s| s.version_or_timeout = 4);
    assert_eq!(t.apply_from(&set, CALLER, &|_| true), Outcome::UnknownIcon);
    let m = modify(|_| {});
    assert_eq!(t.apply_from(&m, CALLER, &|_| true), Outcome::Added);
    assert_eq!(t.get(&key_of(&m.nid)).unwrap().version, 4);
}

#[test]
fn a_remembered_version_is_not_given_to_another_process_nor_to_a_fresh_add_nor_after_a_delete() {
    let apply = |t: &mut IconTable, p: &Packet, caller| t.apply_from(p, caller, &|_| true);
    let set = packet(NIM_SETVERSION, |s| s.version_or_timeout = 4);
    let m = modify(|_| {});
    // Another process's modify.
    let mut t = IconTable::default();
    apply(&mut t, &set, CALLER);
    assert_eq!(apply(&mut t, &m, CALLER + 1), Outcome::Added);
    assert_eq!(t.get(&key_of(&m.nid)).unwrap().version, 0);
    // A fresh add starts at version 0 (the app sends its own `NIM_SETVERSION` after it).
    let mut t = IconTable::default();
    apply(&mut t, &set, CALLER);
    apply(&mut t, &packet(NIM_ADD, |_| {}), CALLER);
    assert_eq!(t.get(&key_of(&m.nid)).unwrap().version, 0);
    // A delete forgets it.
    let mut t = IconTable::default();
    apply(&mut t, &set, CALLER);
    apply(&mut t, &packet(NIM_DELETE, |_| {}), CALLER);
    assert_eq!(apply(&mut t, &m, CALLER), Outcome::Added);
    assert_eq!(t.get(&key_of(&m.nid)).unwrap().version, 0);
    // Only the versions the shell knows are remembered.
    let mut t = IconTable::default();
    apply(
        &mut t,
        &packet(NIM_SETVERSION, |s| s.version_or_timeout = 9),
        CALLER,
    );
    assert_eq!(apply(&mut t, &m, CALLER), Outcome::Added);
    assert_eq!(t.get(&key_of(&m.nid)).unwrap().version, 0);
}

#[test]
fn the_remembered_versions_are_bounded() {
    let mut t = IconTable::default();
    for uid in 0..(MAX_PENDING_VERSIONS as u32 * 2) {
        let set = packet(NIM_SETVERSION, |s| {
            s.uid = uid;
            s.version_or_timeout = 4;
        });
        t.apply_from(&set, CALLER, &|_| true);
    }
    assert_eq!(t.pending_versions.len(), MAX_PENDING_VERSIONS);
}
