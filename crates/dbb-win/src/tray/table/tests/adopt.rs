//! An icon whose `NIM_ADD` went to explorer reaches us by its `NIM_MODIFY` and is adopted, once explorer says it holds it.

use super::*;

const CALLER: u32 = 4242;

fn modify(f: impl FnOnce(&mut Spec)) -> Packet {
    packet(NIM_MODIFY, |s| {
        s.flags = NIF_MESSAGE | NIF_ICON;
        f(s);
    })
}

fn apply(t: &mut IconTable, p: &Packet, caller: u32) -> Outcome {
    t.apply_from(p, caller, &|_| true)
}

/// What the host does when explorer answers `TRUE` to the forwarded call: the table says `Adoptable`, then `adopt`.
fn adopt(t: &mut IconTable, p: &Packet, caller: u32) -> Outcome {
    assert_eq!(apply(t, p, caller), Outcome::Adoptable);
    t.adopt(p, caller)
}

#[test]
fn a_modify_that_can_show_and_call_back_is_adoptable_and_adopted_only_by_the_host() {
    let mut t = IconTable::default();
    let m = modify(|s| s.tip = "x".into());
    assert_eq!(apply(&mut t, &m, CALLER), Outcome::Adoptable);
    assert!(
        t.is_empty(),
        "nothing is held until explorer says it holds the icon"
    );
    assert_eq!(t.adopt(&m, CALLER), Outcome::Added);
    let icon = t.get(&key_of(&m.nid)).unwrap();
    assert_eq!(
        (icon.callback_msg, icon.hicon, icon.owner_pid, icon.version),
        (0x401, 0x30ABC, CALLER, 0)
    );
    assert_eq!(t.len(), 1);
    // The next update is an ordinary modify.
    assert_eq!(apply(&mut t, &m, CALLER), Outcome::Modified);
    assert_eq!(t.len(), 1);
    assert_eq!(
        t.adopt(&m, CALLER),
        Outcome::UnknownIcon,
        "an icon we hold is not adopted again"
    );
}

#[test]
fn a_modify_without_what_a_click_needs_stays_unknown() {
    let mut t = IconTable::default();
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
    for p in [&tip_only, &no_icon, &no_picture, &no_callback, &no_window] {
        assert_eq!(t.adopt(p, CALLER), Outcome::UnknownIcon);
    }
    assert_eq!(t.adopt(&modify(|_| {}), 0), Outcome::UnknownIcon);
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
    assert_eq!(adopt(&mut t, &m, CALLER), Outcome::Added);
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
fn a_deleted_icon_is_not_brought_back_by_a_late_modify() {
    let m = modify(|_| {});
    // Added and deleted by the app, then an update that was already on its way: no ghost icon.
    let mut t = IconTable::default();
    apply(&mut t, &packet(NIM_ADD, |_| {}), CALLER);
    assert_eq!(
        apply(&mut t, &packet(NIM_DELETE, |_| {}), CALLER),
        Outcome::Deleted
    );
    assert_eq!(apply(&mut t, &m, CALLER), Outcome::UnknownIcon);
    assert_eq!(t.adopt(&m, CALLER), Outcome::UnknownIcon);
    assert!(t.is_empty());
    // An icon explorer held, deleted through us: the same.
    let mut t = IconTable::default();
    assert_eq!(
        apply(&mut t, &packet(NIM_DELETE, |_| {}), CALLER),
        Outcome::UnknownIcon
    );
    assert_eq!(apply(&mut t, &m, CALLER), Outcome::UnknownIcon);
    assert_eq!(t.adopt(&m, CALLER), Outcome::UnknownIcon);
    assert!(t.is_empty());
    // The app adds it again: it is held, and a later delete and add start over.
    assert_eq!(
        apply(&mut t, &packet(NIM_ADD, |_| {}), CALLER),
        Outcome::Added
    );
    apply(&mut t, &packet(NIM_DELETE, |_| {}), CALLER);
    apply(&mut t, &packet(NIM_ADD, |_| {}), CALLER);
    apply(&mut t, &packet(NIM_DELETE, |_| {}), CALLER);
    assert_eq!(t.adopt(&m, CALLER), Outcome::UnknownIcon);
}

#[test]
fn an_icon_added_with_a_guid_and_deleted_is_not_brought_back_by_its_window_and_id() {
    let mut t = IconTable::default();
    let add = packet(NIM_ADD, |s| {
        s.flags |= NIF_GUID;
        s.guid = [7; 16];
    });
    apply(&mut t, &add, CALLER);
    let delete = packet(NIM_DELETE, |s| {
        s.flags = NIF_GUID;
        s.guid = [7; 16];
    });
    assert_eq!(apply(&mut t, &delete, CALLER), Outcome::Deleted);
    // The update names the icon by window and id only.
    assert_eq!(apply(&mut t, &modify(|_| {}), CALLER), Outcome::UnknownIcon);
    assert!(t.is_empty());
}

#[test]
fn the_deleted_list_is_bounded_and_forgets_the_oldest() {
    let mut t = IconTable::default();
    for uid in 0..(MAX_DELETED as u32 * 2) {
        apply(&mut t, &packet(NIM_DELETE, |s| s.uid = uid + 100), CALLER);
    }
    assert_eq!(t.deleted.len(), MAX_DELETED);
    let oldest = modify(|s| s.uid = 100);
    assert_eq!(adopt(&mut t, &oldest, CALLER), Outcome::Added);
    let newest = modify(|s| s.uid = 100 + MAX_DELETED as u32 * 2 - 1);
    assert_eq!(apply(&mut t, &newest, CALLER), Outcome::UnknownIcon);
}

#[test]
fn a_version_set_for_an_unknown_icon_comes_along_when_the_same_process_modifies_it() {
    let mut t = IconTable::default();
    let set = packet(NIM_SETVERSION, |s| s.version_or_timeout = 4);
    assert_eq!(apply(&mut t, &set, CALLER), Outcome::UnknownIcon);
    let m = modify(|_| {});
    assert_eq!(adopt(&mut t, &m, CALLER), Outcome::Added);
    assert_eq!(t.get(&key_of(&m.nid)).unwrap().version, 4);
}

#[test]
fn a_remembered_version_is_not_given_to_another_process_nor_to_a_fresh_add_nor_after_a_delete() {
    let set = packet(NIM_SETVERSION, |s| s.version_or_timeout = 4);
    let m = modify(|_| {});
    // Another process's modify.
    let mut t = IconTable::default();
    apply(&mut t, &set, CALLER);
    assert_eq!(adopt(&mut t, &m, CALLER + 1), Outcome::Added);
    assert_eq!(t.get(&key_of(&m.nid)).unwrap().version, 0);
    // A fresh add starts at version 0 (the app sends its own `NIM_SETVERSION` after it).
    let mut t = IconTable::default();
    apply(&mut t, &set, CALLER);
    apply(&mut t, &packet(NIM_ADD, |_| {}), CALLER);
    assert_eq!(t.get(&key_of(&m.nid)).unwrap().version, 0);
    // A delete forgets it (and the icon is not brought back by the modify either: see the test of the deleted list).
    let mut t = IconTable::default();
    apply(&mut t, &set, CALLER);
    apply(&mut t, &packet(NIM_DELETE, |_| {}), CALLER);
    assert!(t.pending_versions.is_empty());
    // Only the versions the shell knows are remembered.
    let mut t = IconTable::default();
    apply(
        &mut t,
        &packet(NIM_SETVERSION, |s| s.version_or_timeout = 9),
        CALLER,
    );
    assert_eq!(adopt(&mut t, &m, CALLER), Outcome::Added);
    assert_eq!(t.get(&key_of(&m.nid)).unwrap().version, 0);
}

#[test]
fn the_remembered_versions_are_bounded_and_the_oldest_makes_room() {
    let mut t = IconTable::default();
    let total = MAX_PENDING_VERSIONS as u32 * 2;
    for uid in 0..total {
        let set = packet(NIM_SETVERSION, |s| {
            s.uid = uid;
            s.version_or_timeout = 4;
        });
        apply(&mut t, &set, CALLER);
    }
    assert_eq!(t.pending_versions.len(), MAX_PENDING_VERSIONS);
    let version_of = |t: &mut IconTable, uid| {
        let m = modify(|s| s.uid = uid);
        assert_eq!(adopt(t, &m, CALLER), Outcome::Added);
        t.get(&key_of(&m.nid)).unwrap().version
    };
    assert_eq!(version_of(&mut t, 0), 0, "the oldest was dropped");
    assert_eq!(version_of(&mut t, total - 1), 4, "the newest is kept");
}

#[test]
fn the_versions_of_a_process_that_ended_are_forgotten() {
    let mut t = IconTable::default();
    for (uid, pid) in [(1, CALLER), (2, CALLER + 1), (3, CALLER)] {
        let set = packet(NIM_SETVERSION, |s| {
            s.uid = uid;
            s.version_or_timeout = 4;
        });
        apply(&mut t, &set, pid);
    }
    t.forget_pid(CALLER);
    assert_eq!(t.pending_versions.len(), 1);
    let kept = modify(|s| s.uid = 2);
    assert_eq!(adopt(&mut t, &kept, CALLER + 1), Outcome::Added);
    assert_eq!(t.get(&key_of(&kept.nid)).unwrap().version, 4);
}
