use super::*;
use crate::tray::payload::{parse, NIM_DELETE};
use crate::tray::table::{restore_key, IconKey, IconTable, Outcome, MAX_ICONS as TABLE_MAX};

fn icon(uid: u32) -> SavedIcon {
    SavedIcon {
        hwnd: 0x12ef_1128,
        uid,
        pid: 2712,
        exe: "C:\\Users\\a\\AppData\\Roaming\\Spotify\\Spotify.exe".into(),
        guid: None,
        callback_msg: 0xe000,
        version: 3,
        state: 0,
        show_tip: false,
        tip: "Spotify \"Free\" \u{e9}".into(),
        picture: Picture::fit(2, 1, &[1, 2, 3, 255, 4, 5, 6, 128]),
    }
}

#[test]
fn what_is_saved_is_read_back_whole_with_and_without_a_guid_and_a_picture() {
    let mut with_guid = icon(0);
    with_guid.guid = Some([7; 16]);
    with_guid.picture = None;
    with_guid.state = 1;
    with_guid.show_tip = true;
    let set = SavedSet {
        icons: vec![icon(0), with_guid, icon(9)],
    };
    assert_eq!(SavedSet::from_json(&set.to_json()), Ok(set));
}

#[test]
fn text_that_is_not_a_list_is_an_error_and_an_entry_that_cannot_be_put_back_is_skipped() {
    for text in ["", "{", "[1, 2]", "{\"icons\": \"no\"}", "{\"icons\": 3}"] {
        assert!(SavedSet::from_json(text).is_err(), "{text:?}");
    }
    assert_eq!(
        SavedSet::from_json("{\"icons\": []}"),
        Ok(SavedSet::default())
    );
    let good = icon(1);
    let mut entries: Vec<serde_json::Value> = Vec::new();
    let value = |f: &dyn Fn(&mut SavedIcon)| {
        let mut i = icon(2);
        f(&mut i);
        serde_json::from_str::<serde_json::Value>(&SavedSet { icons: vec![i] }.to_json()).unwrap()
            ["icons"][0]
            .clone()
    };
    entries.push(value(&|i| i.hwnd = 0));
    entries.push(value(&|i| i.pid = 0));
    entries.push(value(&|i| i.callback_msg = 0));
    entries.push(value(&|i| i.exe.clear()));
    entries.push(serde_json::json!({"hwnd": "x"}));
    entries.push(serde_json::json!(5));
    entries.push(
        serde_json::from_str(
            &SavedSet {
                icons: vec![good.clone()],
            }
            .to_json(),
        )
        .map(|v: serde_json::Value| v["icons"][0].clone())
        .unwrap(),
    );
    let text = serde_json::json!({ "icons": entries }).to_string();
    assert_eq!(SavedSet::from_json(&text).unwrap().icons, [good]);
}

#[test]
fn a_bad_picture_leaves_the_icon_without_one_and_a_bad_guid_drops_the_entry() {
    let doc = |patch: &dyn Fn(&mut serde_json::Value)| {
        let mut v: serde_json::Value = serde_json::from_str(
            &SavedSet {
                icons: vec![icon(1)],
            }
            .to_json(),
        )
        .unwrap();
        patch(&mut v["icons"][0]);
        v.to_string()
    };
    for patch in [
        &(|e: &mut serde_json::Value| e["rgba"] = "!!!!".into()) as &dyn Fn(&mut serde_json::Value),
        &|e| e["w"] = 3.into(),
        &|e| e["w"] = 4000.into(),
        &|e| e["rgba"] = "AAAA".into(),
    ] {
        let set = SavedSet::from_json(&doc(patch)).unwrap();
        assert_eq!(set.icons.len(), 1);
        assert_eq!(set.icons[0].picture, None);
    }
    let set = SavedSet::from_json(&doc(&|e| e["guid"] = "xyz".into())).unwrap();
    assert!(set.icons.is_empty(), "a GUID that is not one is no icon");
}

#[test]
fn the_list_is_bounded_when_written_and_when_read() {
    let set = SavedSet {
        icons: (0..MAX_ICONS as u32 + 40).map(icon).collect(),
    };
    let text = set.to_json();
    assert_eq!(SavedSet::from_json(&text).unwrap().icons.len(), MAX_ICONS);
    let huge = format!(
        "{{\"icons\": [], \"pad\": \"{}\"}}",
        "x".repeat(MAX_FILE_BYTES as usize)
    );
    assert!(SavedSet::from_json(&huge).is_err());
}

#[test]
fn a_callback_below_wm_user_drops_the_entry_and_an_odd_version_is_read_as_zero() {
    let doc = |patch: &dyn Fn(&mut serde_json::Value)| {
        let mut v: serde_json::Value = serde_json::from_str(
            &SavedSet {
                icons: vec![icon(1)],
            }
            .to_json(),
        )
        .unwrap();
        patch(&mut v["icons"][0]);
        v.to_string()
    };
    for bad in [0u32, 1, 0x1c, 0x3ff] {
        let set = SavedSet::from_json(&doc(&|e| e["callback"] = bad.into())).unwrap();
        assert!(set.icons.is_empty(), "callback {bad:#x}");
    }
    let set = SavedSet::from_json(&doc(&|e| e["callback"] = 0x400.into())).unwrap();
    assert_eq!(
        set.icons[0].callback_msg, 0x400,
        "WM_USER itself is an app's"
    );
    for (ver, want) in [
        (0u32, 0u32),
        (3, 3),
        (4, 4),
        (1, 0),
        (2, 0),
        (5, 0),
        (9999, 0),
    ] {
        let set = SavedSet::from_json(&doc(&|e| e["ver"] = ver.into())).unwrap();
        assert_eq!(set.icons[0].version, want, "ver {ver}");
    }
    let set = SavedSet::from_json(&doc(&|e| e["ver"] = "x".into())).unwrap();
    assert_eq!(set.icons[0].version, 0, "not a number");
}

#[test]
fn a_picture_is_kept_as_is_within_the_bound_and_shrunk_above_it() {
    let small: Vec<u8> = (0..16 * 16 * 4).map(|i| i as u8).collect();
    let p = Picture::fit(16, 16, &small).unwrap();
    assert_eq!((p.w, p.h, p.rgba), (16, 16, small));
    // 64 x 32 of a column ramp: shrunk to 32 x 16, each pixel one of the source's.
    let mut big = Vec::new();
    for _y in 0..32u32 {
        for x in 0..64u32 {
            big.extend_from_slice(&[x as u8, 0, 0, 255]);
        }
    }
    let p = Picture::fit(64, 32, &big).unwrap();
    assert_eq!((p.w, p.h), (32, 16));
    assert_eq!(p.rgba.len(), 32 * 16 * 4);
    assert_eq!(p.rgba[0], 1, "the middle of the first 2 x 2 block");
    assert_eq!(p.rgba[31 * 4], 63);
    // A tall thin one keeps one pixel of width at least.
    let thin = vec![9u8; 200 * 4];
    let p = Picture::fit(1, 200, &thin).unwrap();
    assert_eq!((p.w, p.h), (1, 32));
    // Sizes that do not match the bytes, or are empty, are no picture.
    assert!(Picture::fit(2, 2, &[0; 15]).is_none());
    assert!(Picture::fit(0, 2, &[]).is_none());
    assert!(Picture::fit(u32::MAX, u32::MAX, &[0; 4]).is_none());
}

#[test]
fn base64_round_trips_every_length_and_refuses_what_is_not_base64() {
    for n in 0..40usize {
        let bytes: Vec<u8> = (0..n).map(|i| (i * 37 + 11) as u8).collect();
        assert_eq!(b64_decode(&b64_encode(&bytes)), Some(bytes), "{n}");
    }
    assert_eq!(b64_encode(b"Man"), "TWFu");
    assert_eq!(b64_encode(b"Ma"), "TWE=");
    assert_eq!(b64_encode(b"M"), "TQ==");
    for bad in [
        "T", "TWF", "TW=u", "=WFu", "TQ==TQ==", "TW*=", "T===", "TWFu\n",
    ] {
        assert_eq!(b64_decode(bad), None, "{bad:?}");
    }
}

#[test]
fn the_probe_names_the_icon_and_carries_no_data() {
    let p = parse(&probe_payload(0x10, 5, None)).unwrap();
    assert_eq!(
        (p.message, p.nid.hwnd, p.nid.uid, p.nid.flags),
        (NIM_MODIFY, 0x10, 5, 0)
    );
    assert_eq!(p.nid.hicon, 0);
    assert!(p.nid.tip.is_empty());
    // A GUID icon is named by the GUID, which needs `NIF_GUID` and nothing else.
    let p = parse(&probe_payload(0x10, 5, Some([3; 16]))).unwrap();
    assert_eq!(p.nid.flags, NIF_GUID);
    assert_eq!(p.nid.guid, Some([3; 16]));
    // An all-zero GUID is no GUID.
    let p = parse(&probe_payload(0x10, 5, Some([0; 16]))).unwrap();
    assert_eq!(p.nid.flags, 0);
}

#[test]
fn a_restored_icon_is_an_add_from_its_process_at_its_saved_state() {
    let mut t = IconTable::default();
    assert_eq!(t.restore(&icon(0)), Outcome::Added);
    let i = t.get(&restore_key(&icon(0))).unwrap();
    assert_eq!(
        (
            i.hwnd,
            i.uid,
            i.owner_pid,
            i.version,
            i.callback_msg,
            i.tip.as_str()
        ),
        (0x12ef_1128, 0, 2712, 3, 0xe000, "Spotify \"Free\" \u{e9}")
    );
    assert!(t.owned_by(2712));
    let mut g = icon(1);
    g.guid = Some([8; 16]);
    assert_eq!(t.restore(&g), Outcome::Added);
    assert!(matches!(restore_key(&g), IconKey::Guid(_)));
    assert!(t.get(&IconKey::Guid([8; 16])).is_some());
}

#[test]
fn an_icon_that_is_held_or_was_deleted_lately_is_not_restored() {
    use crate::tray::payload::synth::{build, Spec};
    let spec = |message, uid| Spec {
        message,
        hwnd: 0x12ef_1128,
        uid,
        ..Spec::default()
    };
    let mut t = IconTable::default();
    // Held already (the app added it again): nothing changes, not even its tip.
    t.apply(&parse(&build(&spec(crate::tray::payload::NIM_ADD, 0))).unwrap());
    let before = t.get(&restore_key(&icon(0))).unwrap().clone();
    assert!(!t.can_restore(&icon(0)));
    assert_eq!(t.restore(&icon(0)), Outcome::UnknownIcon);
    assert_eq!(t.get(&restore_key(&icon(0))), Some(&before));
    assert_eq!(t.len(), 1);
    // The same window and id under a GUID key is the same icon.
    let mut g = icon(0);
    g.guid = Some([8; 16]);
    assert_eq!(t.restore(&g), Outcome::UnknownIcon);
    // Deleted by the app: by its window and id, or by its GUID.
    t.apply(&parse(&build(&spec(NIM_DELETE, 4))).unwrap());
    assert_eq!(t.restore(&icon(4)), Outcome::UnknownIcon);
    let mut named = spec(NIM_DELETE, 6);
    named.flags = NIF_GUID;
    named.guid = [8; 16];
    t.apply(&parse(&build(&named)).unwrap());
    let mut g6 = icon(6);
    g6.guid = Some([8; 16]);
    assert_eq!(t.restore(&g6), Outcome::UnknownIcon);
    assert_eq!(t.restore(&icon(7)), Outcome::Added, "another icon is fine");
}

#[test]
fn a_version_the_process_set_meanwhile_wins_and_a_full_table_refuses() {
    use crate::tray::payload::synth::{build, Spec};
    let mut t = IconTable::default();
    let set = Spec {
        message: crate::tray::payload::NIM_SETVERSION,
        hwnd: 0x12ef_1128,
        uid: 0,
        version_or_timeout: 4,
        ..Spec::default()
    };
    t.apply_from(&parse(&build(&set)).unwrap(), 2712, &|_| true);
    assert_eq!(t.restore(&icon(0)), Outcome::Added);
    assert_eq!(t.get(&restore_key(&icon(0))).unwrap().version, 4);
    // A version another process set is not the app's.
    let mut other = icon(1);
    other.pid = 99;
    t.apply_from(
        &parse(&build(&Spec {
            uid: 1,
            ..set.clone()
        }))
        .unwrap(),
        2712,
        &|_| true,
    );
    assert_eq!(t.restore(&other), Outcome::Added);
    assert_eq!(
        t.get(&restore_key(&other)).unwrap().version,
        3,
        "the saved one"
    );
    let mut full = IconTable::default();
    for uid in 0..TABLE_MAX as u32 {
        let mut i = icon(uid);
        i.hwnd = 0x100 + uid as isize;
        assert_eq!(full.restore(&i), Outcome::Added);
    }
    assert_eq!(full.restore(&icon(0)), Outcome::TableFull);
}
