use super::*;
use crate::tray::payload::synth::{build, Spec};
use crate::tray::payload::{parse, Tier, NIF_INFO};

mod adopt;
mod guid;

fn packet(message: u32, f: impl FnOnce(&mut Spec)) -> Packet {
    let mut s = Spec {
        message,
        ..Spec::default()
    };
    f(&mut s);
    parse(&build(&s)).unwrap()
}

#[test]
fn add_modify_delete() {
    let mut t = IconTable::default();
    assert_eq!(t.apply(&packet(NIM_ADD, |_| {})), Outcome::Added);
    assert_eq!(t.apply(&packet(NIM_ADD, |_| {})), Outcome::Modified);
    assert_eq!(t.len(), 1);
    // Modify with only NIF_TIP changes only the tip.
    let m = packet(NIM_MODIFY, |s| {
        s.flags = NIF_TIP;
        s.tip = "new".into();
        s.callback_msg = 0x999;
        s.hicon = 5;
    });
    assert_eq!(t.apply(&m), Outcome::Modified);
    let icon = t.get(&key_of(&m.nid)).unwrap();
    assert_eq!(
        (icon.tip.as_str(), icon.callback_msg, icon.hicon),
        ("new", 0x401, 0x30ABC)
    );
    // Modify with NIF_ICON | NIF_MESSAGE changes those.
    let m2 = packet(NIM_MODIFY, |s| {
        s.flags = NIF_ICON | NIF_MESSAGE;
        s.callback_msg = 0x999;
        s.hicon = 5;
    });
    t.apply(&m2);
    let icon = t.get(&key_of(&m2.nid)).unwrap();
    assert_eq!(
        (icon.tip.as_str(), icon.callback_msg, icon.hicon),
        ("new", 0x999, 5)
    );
    assert_eq!(t.apply(&packet(NIM_DELETE, |_| {})), Outcome::Deleted);
    assert_eq!(t.apply(&packet(NIM_DELETE, |_| {})), Outcome::UnknownIcon);
    assert_eq!(t.len(), 0);
}

#[test]
fn modify_of_an_unknown_icon_and_other_ids() {
    let mut t = IconTable::default();
    assert_eq!(t.apply(&packet(NIM_MODIFY, |_| {})), Outcome::UnknownIcon);
    t.apply(&packet(NIM_ADD, |s| s.uid = 1));
    t.apply(&packet(NIM_ADD, |s| s.uid = 2));
    t.apply(&packet(NIM_ADD, |s| {
        s.uid = 1;
        s.hwnd = 99;
    }));
    assert_eq!(t.len(), 3, "the key is (hwnd, uid)");
}

#[test]
fn state_changes_only_the_masked_bits() {
    let mut t = IconTable::default();
    let add = packet(NIM_ADD, |s| {
        s.flags = NIF_STATE | NIF_MESSAGE;
        s.state = 0b11;
        s.state_mask = 0b11;
    });
    t.apply(&add);
    let m = packet(NIM_MODIFY, |s| {
        s.flags = NIF_STATE;
        s.state = 0b00;
        s.state_mask = 0b10;
    });
    t.apply(&m);
    assert_eq!(t.get(&key_of(&m.nid)).unwrap().state, 0b01);
    // V1 has no state: the field reads as zero with a zero mask, nothing changes.
    let v1 = packet(NIM_MODIFY, |s| {
        s.tier = Tier::V1;
        s.flags = NIF_STATE;
    });
    t.apply(&v1);
    assert_eq!(t.get(&key_of(&v1.nid)).unwrap().state, 0b01);
}

#[test]
fn guid_key_wins_only_with_the_flag_and_a_non_zero_guid() {
    let g = packet(NIM_ADD, |s| {
        s.flags = NIF_GUID | NIF_ICON;
        s.guid = [3; 16];
    });
    assert_eq!(key_of(&g.nid), IconKey::Guid([3; 16]));
    let no_flag = packet(NIM_ADD, |s| s.guid = [3; 16]);
    assert!(matches!(key_of(&no_flag.nid), IconKey::Id { .. }));
    let zero = packet(NIM_ADD, |s| s.flags = NIF_GUID);
    assert!(matches!(key_of(&zero.nid), IconKey::Id { .. }));
    // The same icon under another hwnd (an app restarted) is still the one icon.
    let mut t = IconTable::default();
    t.apply(&g);
    let g2 = packet(NIM_ADD, |s| {
        s.flags = NIF_GUID | NIF_ICON;
        s.guid = [3; 16];
        s.hwnd = 1234;
    });
    assert_eq!(t.apply(&g2), Outcome::Modified);
    assert_eq!(t.len(), 1);
    assert_eq!(t.get(&key_of(&g.nid)).unwrap().hwnd, 1234);
}

#[test]
fn a_repeated_add_by_the_owner_updates_the_icon_and_keeps_its_place_and_version() {
    let mut t = IconTable::default();
    let first = packet(NIM_ADD, |s| {
        s.flags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        s.tip = "old".into();
        s.hicon = 5;
    });
    assert_eq!(t.apply(&first), Outcome::Added);
    t.apply(&packet(NIM_SETVERSION, |s| s.version_or_timeout = 4));
    let key = key_of(&first.nid);
    let seq = t.get(&key).unwrap().seq;
    let again = packet(NIM_ADD, |s| {
        s.flags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        s.tip = "new".into();
        s.hicon = 9;
        s.callback_msg = 0x8054;
    });
    assert_eq!(t.apply(&again), Outcome::Modified);
    let icon = t.get(&key).unwrap();
    assert_eq!(
        (
            icon.tip.as_str(),
            icon.hicon,
            icon.callback_msg,
            icon.version,
            icon.seq
        ),
        ("new", 9, 0x8054, 4, seq)
    );
    assert_eq!(t.len(), 1);
}

#[test]
fn set_version_accepts_0_3_4_and_refuses_the_rest() {
    let mut t = IconTable::default();
    let add = packet(NIM_ADD, |_| {});
    t.apply(&add);
    for (v, want) in [
        (4, Outcome::VersionSet(4)),
        (3, Outcome::VersionSet(3)),
        (0, Outcome::VersionSet(0)),
        (1, Outcome::BadVersion(1)),
        (5, Outcome::BadVersion(5)),
        (u32::MAX, Outcome::BadVersion(u32::MAX)),
    ] {
        let p = packet(NIM_SETVERSION, |s| s.version_or_timeout = v);
        assert_eq!(t.apply(&p), want);
    }
    t.apply(&packet(NIM_SETVERSION, |s| s.version_or_timeout = 4));
    assert_eq!(t.get(&key_of(&add.nid)).unwrap().version, 4);
    assert_eq!(
        t.apply(&packet(NIM_SETVERSION, |s| {
            s.uid = 77;
            s.version_or_timeout = 4;
        })),
        Outcome::UnknownIcon
    );
}

#[test]
fn setfocus_and_a_balloon_leave_the_table_alone() {
    let mut t = IconTable::default();
    let add = packet(NIM_ADD, |_| {});
    t.apply(&add);
    let before = t.get(&key_of(&add.nid)).unwrap().clone();
    assert_eq!(t.apply(&packet(NIM_SETFOCUS, |_| {})), Outcome::Focus);
    let balloon = packet(NIM_MODIFY, |s| {
        s.flags = NIF_INFO;
        s.info = "hello".into();
    });
    t.apply(&balloon);
    assert_eq!(t.get(&key_of(&add.nid)).unwrap(), &before);
}

#[test]
fn the_table_is_bounded() {
    let mut t = IconTable::default();
    for i in 0..MAX_ICONS as u32 {
        assert_eq!(t.apply(&packet(NIM_ADD, |s| s.uid = i)), Outcome::Added);
    }
    assert_eq!(
        t.apply(&packet(NIM_ADD, |s| s.uid = u32::MAX)),
        Outcome::TableFull
    );
    // A delete makes room again.
    t.apply(&packet(NIM_DELETE, |s| s.uid = 0));
    assert_eq!(
        t.apply(&packet(NIM_ADD, |s| s.uid = u32::MAX)),
        Outcome::Added
    );
}

#[test]
fn an_icon_remembers_its_order_and_a_hidden_state_leaves_the_visible_list() {
    let mut t = IconTable::default();
    for (uid, hidden) in [(5u32, false), (2, true), (9, false)] {
        t.apply(&packet(NIM_ADD, |s| {
            s.uid = uid;
            s.flags = NIF_MESSAGE | NIF_STATE;
            s.state = if hidden { NIS_HIDDEN } else { 0 };
            s.state_mask = NIS_HIDDEN;
        }));
    }
    assert_eq!(
        t.ordered().iter().map(|i| i.uid).collect::<Vec<_>>(),
        [5, 2, 9],
        "the order of the adds, not the ids"
    );
    assert_eq!(
        t.visible().iter().map(|i| i.uid).collect::<Vec<_>>(),
        [5, 9]
    );
    // The app shows the hidden one later, and hides another: the order does not change.
    t.apply(&packet(NIM_MODIFY, |s| {
        s.uid = 2;
        s.flags = NIF_STATE;
        s.state = 0;
        s.state_mask = NIS_HIDDEN;
    }));
    t.apply(&packet(NIM_MODIFY, |s| {
        s.uid = 5;
        s.flags = NIF_STATE;
        s.state = NIS_HIDDEN;
        s.state_mask = NIS_HIDDEN;
    }));
    assert_eq!(
        t.visible().iter().map(|i| i.uid).collect::<Vec<_>>(),
        [2, 9]
    );
    assert_eq!(t.len(), 3);
    // A delete and a new add: the new one is last.
    t.apply(&packet(NIM_DELETE, |s| s.uid = 2));
    t.apply(&packet(NIM_ADD, |s| s.uid = 2));
    assert_eq!(
        t.ordered().iter().map(|i| i.uid).collect::<Vec<_>>(),
        [5, 9, 2]
    );
}

#[test]
fn a_window_that_went_away_takes_its_icons_with_it() {
    let mut t = IconTable::default();
    for (hwnd, uid) in [(10isize, 1u32), (10, 2), (20, 1), (30, 1)] {
        t.apply(&packet(NIM_ADD, |s| {
            s.hwnd = hwnd;
            s.uid = uid;
        }));
    }
    assert_eq!(t.windows(), [10, 20, 30]);
    assert_eq!(t.remove_window(10), 2);
    assert_eq!(t.remove_window(10), 0);
    assert_eq!(t.windows(), [20, 30]);
    // `retain` with a liveness test (the shell asks `IsWindow`).
    assert_eq!(t.retain(|i| i.hwnd != 30), 1);
    assert_eq!(t.len(), 1);
    assert!(!t.is_empty());
    assert_eq!(t.retain(|_| false), 1);
    assert!(t.is_empty());
}

#[test]
fn the_standard_tooltip_follows_the_last_call_that_spoke_of_tips() {
    let mut t = IconTable::default();
    let add = packet(NIM_ADD, |s| s.flags = NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP);
    t.apply(&add);
    let key = key_of(&add.nid);
    assert!(t.get(&key).unwrap().show_tip);
    // A modify of only the icon does not speak of tips: unchanged.
    t.apply(&packet(NIM_MODIFY, |s| s.flags = NIF_ICON));
    assert!(t.get(&key).unwrap().show_tip);
    // A modify with a tip and no `NIF_SHOWTIP`: the app draws its own now.
    t.apply(&packet(NIM_MODIFY, |s| s.flags = NIF_TIP));
    assert!(!t.get(&key).unwrap().show_tip);
}

#[test]
fn click_events_by_version_and_button() {
    for v in [0, 3] {
        assert_eq!(
            click_events(v, Button::Left, false),
            [WM_LBUTTONDOWN, WM_LBUTTONUP]
        );
        assert_eq!(
            click_events(v, Button::Left, true),
            [WM_LBUTTONDBLCLK, WM_LBUTTONUP]
        );
        assert_eq!(
            click_events(v, Button::Right, false),
            [WM_RBUTTONDOWN, WM_RBUTTONUP]
        );
    }
    // Version 4: the plain mouse messages (in the version 4 encoding), then the documented event.
    assert_eq!(
        click_events(4, Button::Left, false),
        [WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT]
    );
    // A double click is the first click (down, up, `NIN_SELECT`) and then this one: `NIN_SELECT` once, not twice.
    assert_eq!(
        click_events(4, Button::Left, true),
        [WM_LBUTTONDBLCLK, WM_LBUTTONUP]
    );
    assert_eq!(
        click_events(4, Button::Right, false),
        [WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU]
    );
    assert_eq!(
        click_events(4, Button::Right, true),
        [WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU]
    );
    // A key is no mouse.
    assert_eq!(key_events(4, Button::Left), [NIN_KEYSELECT]);
    assert_eq!(key_events(4, Button::Right), [WM_CONTEXTMENU]);
    assert_eq!(key_events(0, Button::Left), [WM_LBUTTONDOWN, WM_LBUTTONUP]);
    assert_eq!(key_events(3, Button::Right), [WM_RBUTTONDOWN, WM_RBUTTONUP]);
}

#[test]
fn every_event_a_click_or_a_hover_posts_has_a_name_for_the_log() {
    for e in [
        WM_MOUSEMOVE,
        WM_LBUTTONDOWN,
        WM_LBUTTONUP,
        WM_LBUTTONDBLCLK,
        WM_RBUTTONDOWN,
        WM_RBUTTONUP,
        WM_CONTEXTMENU,
        NIN_SELECT,
        NIN_KEYSELECT,
        NIN_POPUPOPEN,
        NIN_POPUPCLOSE,
    ] {
        assert_ne!(event_name(e), "?", "{e:#x}");
    }
    assert_eq!(event_name(WM_CONTEXTMENU), "WM_CONTEXTMENU");
    assert_eq!(event_name(0x1234), "?");
}

#[test]
fn popup_events_only_for_version_4_icons_that_draw_their_own_tip() {
    assert!(wants_popup_events(4, false));
    assert!(
        !wants_popup_events(4, true),
        "the standard tooltip was asked for"
    );
    assert!(!wants_popup_events(3, false) && !wants_popup_events(0, false));
}

#[test]
fn callback_versions_0_to_3() {
    for v in [0, 3] {
        assert_eq!(
            callback_params(v, WM_LBUTTONUP, 7, 100, 200),
            (7, WM_LBUTTONUP as isize)
        );
    }
    assert_eq!(
        callback_params(3, NIN_SELECT, 70000, 0, 0),
        (70000, NIN_SELECT as isize)
    );
}

#[test]
fn callback_version_4_packs_event_id_and_anchor() {
    let (wp, lp) = callback_params(4, WM_CONTEXTMENU, 7, 1500, 1040);
    assert_eq!(wp & 0xFFFF, 1500);
    assert_eq!(wp >> 16, 1040);
    assert_eq!(lp & 0xFFFF, WM_CONTEXTMENU as isize);
    assert_eq!((lp >> 16) & 0xFFFF, 7);
    // Negative anchor (a monitor left of the primary): the low word is the 16-bit two's complement.
    let (wp, _) = callback_params(4, NIN_SELECT, 1, -2560, -5);
    assert_eq!(wp & 0xFFFF, (-2560i16) as u16 as usize);
    assert_eq!(wp >> 16, (-5i16) as u16 as usize);
    // An id of 0x8000 or more makes the dword negative as a signed LPARAM, like MAKELPARAM.
    let (_, lp) = callback_params(4, NIN_POPUPOPEN, 0xFFFF, 0, 0);
    assert_eq!(lp, ((0xFFFFu32 << 16) | NIN_POPUPOPEN) as i32 as isize);
    // Only the low 16 bits of the id and the event are sent.
    let (_, lp) = callback_params(4, 0x1_0000 | WM_MOUSEMOVE, 0x1_0003, 0, 0);
    assert_eq!(lp, ((3u32 << 16) | WM_MOUSEMOVE) as isize);
}
