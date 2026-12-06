use super::*;

/// `guid` icon of `hwnd`, as a call from a window of process `pid` (the table is told the process by the caller).
fn guid_call(message: u32, hwnd: isize, f: impl FnOnce(&mut Spec)) -> Packet {
    packet(message, |s| {
        s.flags = NIF_GUID | NIF_ICON | NIF_MESSAGE;
        s.guid = [9; 16];
        s.hwnd = hwnd;
        f(s);
    })
}

#[test]
fn a_guid_of_another_apps_icon_cannot_change_delete_or_version_it_while_the_owner_lives() {
    let mut t = IconTable::default();
    let (owner, spoofer) = (100u32, 200u32);
    let alive = |_: u32| true;
    assert_eq!(
        t.apply_from(&guid_call(NIM_ADD, 0x10, |_| {}), owner, &alive),
        Outcome::Added
    );
    let key = key_of(&guid_call(NIM_ADD, 0x10, |_| {}).nid);

    // The spoofer's own window (another hwnd, another process) names the owner's GUID.
    let modify = guid_call(NIM_MODIFY, 0x20, |s| {
        s.flags |= NIF_TIP;
        s.tip = "pwned".into();
    });
    assert_eq!(t.apply_from(&modify, spoofer, &alive), Outcome::Refused);
    assert_eq!(
        t.apply_from(
            &guid_call(NIM_SETVERSION, 0x20, |s| s.version_or_timeout = 4),
            spoofer,
            &alive
        ),
        Outcome::Refused
    );
    assert_eq!(
        t.apply_from(&guid_call(NIM_DELETE, 0x20, |_| {}), spoofer, &alive),
        Outcome::Refused
    );
    let icon = t.get(&key).unwrap();
    assert_eq!(
        (icon.hwnd, icon.owner_pid, icon.version, icon.tip.as_str()),
        (0x10, owner, 0, "")
    );
    // An add of the same GUID is a duplicate, as before.
    assert_eq!(
        t.apply_from(&guid_call(NIM_ADD, 0x20, |_| {}), spoofer, &alive),
        Outcome::DuplicateAdd
    );

    // The owner itself (and its other windows) still can.
    assert_eq!(
        t.apply_from(
            &guid_call(NIM_SETVERSION, 0x10, |s| s.version_or_timeout = 4),
            owner,
            &alive
        ),
        Outcome::VersionSet(4)
    );
    assert_eq!(
        t.apply_from(&guid_call(NIM_MODIFY, 0x11, |_| {}), owner, &alive),
        Outcome::Modified
    );
    assert_eq!(
        t.get(&key).unwrap().hwnd,
        0x11,
        "the owner moved the icon to another of its windows"
    );
    assert_eq!(
        t.apply_from(&guid_call(NIM_DELETE, 0x11, |_| {}), owner, &alive),
        Outcome::Deleted
    );
}

#[test]
fn a_call_whose_process_is_unknown_is_not_counted_as_another_apps() {
    // A GUID call with a null or dead `hWnd` has no process to name: the key is a guard against two apps picking the same
    // GUID, not against spoofing, so the call is the owner's as far as we can tell and the owner is not even asked.
    let mut t = IconTable::default();
    let key = key_of(&guid_call(NIM_ADD, 0x10, |_| {}).nid);
    assert_eq!(
        t.apply_from(&guid_call(NIM_ADD, 0x10, |_| {}), 100, &|_| true),
        Outcome::Added
    );
    let modify = guid_call(NIM_MODIFY, 0, |s| {
        s.flags |= NIF_TIP;
        s.tip = "from nowhere".into();
    });
    assert_eq!(
        t.apply_from(&modify, 0, &|_| panic!("an unknown caller asks nothing")),
        Outcome::Modified
    );
    let icon = t.get(&key).unwrap();
    assert_eq!(
        (icon.owner_pid, icon.hwnd, icon.tip.as_str()),
        (100, 0x10, "from nowhere"),
        "the owner and its window are kept"
    );
    assert_eq!(
        t.apply_from(
            &guid_call(NIM_SETVERSION, 0, |s| s.version_or_timeout = 4),
            0,
            &|_| true
        ),
        Outcome::VersionSet(4)
    );
    assert_eq!(
        t.apply_from(&guid_call(NIM_DELETE, 0, |_| {}), 0, &|_| true),
        Outcome::Deleted
    );
    // A known other process is still refused.
    t.apply_from(&guid_call(NIM_ADD, 0x10, |_| {}), 100, &|_| true);
    assert_eq!(
        t.apply_from(&guid_call(NIM_DELETE, 0x20, |_| {}), 200, &|_| true),
        Outcome::Refused
    );
}

#[test]
fn the_owner_is_only_asked_when_another_process_calls() {
    let mut t = IconTable::default();
    t.apply_from(&guid_call(NIM_ADD, 0x10, |_| {}), 100, &|_| true);
    let asked = std::cell::Cell::new(0);
    let counting = |_: u32| {
        asked.set(asked.get() + 1);
        true
    };
    t.apply_from(&guid_call(NIM_MODIFY, 0x10, |_| {}), 100, &counting);
    t.apply_from(&guid_call(NIM_DELETE, 0x10, |_| {}), 100, &counting);
    assert_eq!(
        asked.get(),
        0,
        "the owner's own calls cost no process query"
    );
    // An owner we never knew (0) does not make a call foreign, and `apply` checks nothing.
    let mut u = IconTable::default();
    u.apply(&guid_call(NIM_ADD, 0x10, |_| {}));
    assert_eq!(
        u.apply_from(&guid_call(NIM_MODIFY, 0x20, |_| {}), 300, &|_| panic!(
            "no owner to ask"
        )),
        Outcome::Modified
    );
    assert_eq!(
        u.apply(&guid_call(NIM_DELETE, 0x20, |_| {})),
        Outcome::Deleted,
        "the window the icon moved to"
    );
}

#[test]
fn an_owner_that_is_gone_gives_its_icon_up() {
    let mut t = IconTable::default();
    assert_eq!(
        t.apply_from(&guid_call(NIM_ADD, 0x10, |_| {}), 100, &|_| true),
        Outcome::Added
    );
    t.apply_from(&packet(NIM_ADD, |s| s.uid = 5), 100, &|_| true);
    let dead = |pid: u32| pid != 100;
    let key = key_of(&guid_call(NIM_ADD, 0x10, |_| {}).nid);
    let first_seq = t.get(&key).unwrap().seq;

    // The app started again (another process, the same GUID): its add replaces the dead one's entry, at the end.
    assert_eq!(
        t.apply_from(&guid_call(NIM_ADD, 0x40, |_| {}), 300, &dead),
        Outcome::Added
    );
    let icon = t.get(&key).unwrap();
    assert_eq!((icon.hwnd, icon.owner_pid, icon.version), (0x40, 300, 0));
    assert!(icon.seq > first_seq);
    assert_eq!(t.len(), 2, "replaced, not duplicated");
    assert!(
        t.owned_by(300) && t.owned_by(100),
        "the other icon of the dead process is still its own until the process end is seen"
    );

    // A modify from another process takes a dead owner's icon over.
    let mut u = IconTable::default();
    u.apply_from(&guid_call(NIM_ADD, 0x10, |_| {}), 100, &|_| true);
    assert_eq!(
        u.apply_from(&guid_call(NIM_MODIFY, 0x50, |_| {}), 400, &dead),
        Outcome::Modified
    );
    let taken = u.get(&key).unwrap();
    assert_eq!((taken.hwnd, taken.owner_pid), (0x50, 400));
    assert!(!u.owned_by(100));
}

#[test]
fn a_call_that_names_a_guid_icon_by_window_and_id_finds_it() {
    // The app added the icon with a GUID and sets its version (or changes it) with window and id only.
    let mut t = IconTable::default();
    t.apply_from(&guid_call(NIM_ADD, 0x10, |_| {}), 100, &|_| true);
    let key = key_of(&guid_call(NIM_ADD, 0x10, |_| {}).nid);
    let by_id = |message: u32, f: fn(&mut Spec)| {
        packet(message, |s| {
            s.flags = 0;
            s.hwnd = 0x10;
            f(s);
        })
    };
    assert_eq!(
        t.apply_from(
            &by_id(NIM_SETVERSION, |s| s.version_or_timeout = 4),
            100,
            &|_| true
        ),
        Outcome::VersionSet(4)
    );
    assert_eq!(t.get(&key).unwrap().version, 4);
    assert_eq!(
        t.apply_from(&by_id(NIM_SETFOCUS, |_| {}), 100, &|_| true),
        Outcome::Focus
    );
    assert_eq!(
        t.apply_from(&by_id(NIM_DELETE, |_| {}), 100, &|_| true),
        Outcome::Deleted
    );
    assert_eq!(t.len(), 0);
}

#[test]
fn window_and_id_only_match_an_icon_that_has_that_window_and_id() {
    let mut t = IconTable::default();
    t.apply(&guid_call(NIM_ADD, 0x10, |_| {}));
    // Another window, another id and no window at all name no icon; a call with its own GUID never falls back.
    for (hwnd, uid) in [(0x11, 7), (0x10, 8), (0, 7)] {
        let call = packet(NIM_DELETE, |s| {
            s.flags = 0;
            s.hwnd = hwnd;
            s.uid = uid;
        });
        assert_eq!(t.apply(&call), Outcome::UnknownIcon, "{hwnd:#x} {uid}");
    }
    let other_guid = guid_call(NIM_DELETE, 0x10, |s| s.guid = [8; 16]);
    assert_eq!(t.apply(&other_guid), Outcome::UnknownIcon);
    assert_eq!(t.len(), 1);
    // An add is always a new icon: it does not take the key of an icon that has the same window and id.
    let add = packet(NIM_ADD, |s| {
        s.flags = NIF_MESSAGE;
        s.hwnd = 0x10;
    });
    assert_eq!(t.apply(&add), Outcome::Added);
    assert_eq!(t.len(), 2);
}
