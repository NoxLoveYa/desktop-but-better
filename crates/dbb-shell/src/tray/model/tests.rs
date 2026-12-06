use super::*;
use dbb_win::tray::payload::{
    parse,
    synth::{build, Spec},
    NIF_GUID, NIF_ICON, NIF_MESSAGE, NIF_STATE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NIM_SETVERSION,
};
use dbb_win::tray::table::NIS_HIDDEN;

fn packet(message: u32, f: impl FnOnce(&mut Spec)) -> Packet {
    let mut s = Spec {
        message,
        ..Spec::default()
    };
    f(&mut s);
    parse(&build(&s)).unwrap()
}

fn img(v: u8) -> Arc<Image> {
    Arc::new(Image::new(1, 1, vec![v, v, v, 255]))
}

impl Model {
    /// `apply` with every process alive.
    fn put(&mut self, p: &Packet, image: Option<Arc<Image>>, pid: u32) -> Applied {
        self.apply(p, image, pid, &|_| true)
    }
}

fn guid_packet(message: u32, hwnd: isize, f: impl FnOnce(&mut Spec)) -> Packet {
    packet(message, |s| {
        s.flags = NIF_GUID | NIF_ICON | NIF_MESSAGE | NIF_TIP;
        s.guid = [5; 16];
        s.hwnd = hwnd;
        f(s);
    })
}

#[test]
fn another_apps_guid_changes_nothing_while_the_owner_lives_and_a_restart_replaces_a_dead_owners_icon(
) {
    let mut m = Model::default();
    m.put(
        &guid_packet(NIM_ADD, 0x10, |s| s.tip = "mine".into()),
        Some(img(1)),
        100,
    );
    // A process with its own window names the GUID: refused, nothing visible changes.
    let spoof = m.put(
        &guid_packet(NIM_MODIFY, 0x20, |s| s.tip = "pwned".into()),
        Some(img(9)),
        200,
    );
    assert_eq!(
        (spoof.outcome, spoof.changed, spoof.idle_pid),
        (Outcome::Refused, false, None)
    );
    let del = m.put(&guid_packet(NIM_DELETE, 0x20, |_| {}), None, 200);
    assert_eq!((del.outcome, del.changed), (Outcome::Refused, false));
    let v = m.views();
    assert_eq!(
        (
            v[0].tip.as_str(),
            v[0].pid,
            v[0].hwnd,
            v[0].image.as_ref().unwrap().rgba[0]
        ),
        ("mine", 100, 0x10, 1)
    );

    // The owner is gone: the app started again under the same GUID and its add replaces the entry (and the picture).
    let dead = |pid: u32| pid != 100;
    let again = m.apply(
        &guid_packet(NIM_ADD, 0x30, |s| s.tip = "again".into()),
        Some(img(2)),
        300,
        &dead,
    );
    assert_eq!(
        (again.outcome, again.changed, again.idle_pid),
        (Outcome::Added, true, Some(100))
    );
    let v = m.views();
    assert_eq!(v.len(), 1);
    assert_eq!(
        (
            v[0].tip.as_str(),
            v[0].pid,
            v[0].hwnd,
            v[0].image.as_ref().unwrap().rgba[0]
        ),
        ("again", 300, 0x30, 2)
    );
    assert_eq!(m.pids(), [300], "the dead process is not listed any more");
    assert!(!m.owns(100) && m.owns(300));
}

#[test]
fn only_explorers_own_volume_icon_is_left_out_of_the_list_and_the_count() {
    // The rule: the shell's process and the id seen live; no known shell process hides nothing.
    assert!(is_explorer_volume(900, 900, 100, true));
    assert!(
        !is_explorer_volume(900, 900, 101, true),
        "explorer's microphone, Bluetooth, Safely Remove keep other ids"
    );
    assert!(
        !is_explorer_volume(901, 900, 100, true),
        "another program's icon with the same id is not explorer's"
    );
    assert!(
        !is_explorer_volume(0, 0, 100, true) && !is_explorer_volume(900, 0, 100, true),
        "an unknown shell process hides nothing"
    );
    assert!(
        !is_explorer_volume(900, 900, 100, false),
        "an icon of explorer's with that id but another kind of window stays"
    );
    assert!(
        is_explorer_icon_class("ATL:00007FF90151A050") && !is_explorer_icon_class("Shell_TrayWnd")
    );

    let mut m = Model::default();
    m.set_explorer_pid(900);
    m.put(&packet(NIM_ADD, |s| s.uid = 100), Some(img(1)), 900); // the volume icon
    m.put(&packet(NIM_ADD, |s| s.uid = 101), Some(img(2)), 900); // another explorer icon
    m.put(
        &packet(NIM_ADD, |s| {
            s.uid = 100;
            s.hwnd = 0x99;
        }),
        Some(img(3)),
        777,
    ); // an app's id 100, a window of its own
    let uids: Vec<(u32, u32)> = m.views().iter().map(|v| (v.pid, v.uid)).collect();
    assert_eq!(
        uids,
        [(900, 101), (777, 100)],
        "the volume icon is not listed"
    );
    assert_eq!(
        m.visible_count(|_| true),
        2,
        "the chevron's count and the list agree"
    );
    assert_eq!(
        m.len(),
        3,
        "the host still holds all of them: only the list leaves it out"
    );
}

#[test]
fn the_class_of_the_icons_window_is_the_second_signal_and_a_left_out_icon_reports_no_change() {
    let mut m = Model::default();
    m.set_explorer_pid(900);
    // Window 0x10 is one of explorer's system-icon windows, 0x20 another kind.
    m.set_shell_window_check(|h| h == 0x10);
    let volume = |hwnd: isize| {
        packet(NIM_ADD, move |s| {
            s.uid = 100;
            s.hwnd = hwnd;
        })
    };
    let a = m.put(&volume(0x10), Some(img(1)), 900);
    assert!(!a.changed, "a left-out icon wakes nobody");
    assert!(m.views().is_empty());
    m.put(&volume(0x20), Some(img(2)), 900);
    assert_eq!(
        m.views().len(),
        1,
        "the id alone is not enough: another window's icon stays"
    );
    // An app that refreshes the left-out icon (the volume changes) changes nothing the UI could show.
    let again = m.put(
        &packet(NIM_MODIFY, |s| {
            s.uid = 100;
            s.hwnd = 0x10;
            s.flags = NIF_TIP;
            s.tip = "Speakers: 40%".into();
        }),
        None,
        900,
    );
    assert!(!again.changed);
}

#[test]
fn the_last_icon_of_a_process_that_goes_makes_it_idle() {
    let mut m = Model::default();
    m.put(&packet(NIM_ADD, |s| s.uid = 1), None, 500);
    m.put(&packet(NIM_ADD, |s| s.uid = 2), None, 500);
    let first = m.put(&packet(NIM_DELETE, |s| s.uid = 1), None, 500);
    assert_eq!(
        (first.outcome, first.idle_pid),
        (Outcome::Deleted, None),
        "it still owns another icon"
    );
    let last = m.put(&packet(NIM_DELETE, |s| s.uid = 2), None, 500);
    assert_eq!(last.idle_pid, Some(500), "no wait on it is needed any more");
}

#[test]
fn the_icon_count_skips_icons_whose_window_is_gone_without_removing_them() {
    let mut m = Model::default();
    for (hwnd, uid) in [(10isize, 1u32), (20, 1)] {
        m.put(
            &packet(NIM_ADD, |s| {
                s.hwnd = hwnd;
                s.uid = uid;
            }),
            None,
            1,
        );
    }
    assert_eq!(m.visible_count(|_| true), 2);
    assert_eq!(m.visible_count(|h| h != 10), 1);
    assert_eq!(
        m.len(),
        2,
        "counting removes nothing; the next `prune` does"
    );
}

#[test]
fn an_added_icon_is_visible_with_its_picture_and_its_process() {
    let mut m = Model::default();
    let a = m.put(&packet(NIM_ADD, |_| {}), Some(img(1)), 4242);
    assert_eq!((a.outcome, a.changed), (Outcome::Added, true));
    let v = m.views();
    assert_eq!(v.len(), 1);
    assert_eq!(
        (v[0].uid, v[0].tip.as_str(), v[0].pid, v[0].version),
        (7, "Example tray icon", 4242, 0)
    );
    assert_eq!(
        v[0].image.as_ref().map(|i| i.rgba.clone()),
        Some(vec![1, 1, 1, 255])
    );
    assert_eq!(m.visible_count(|_| true), 1);
}

#[test]
fn a_modify_that_changes_nothing_visible_reports_no_change() {
    let mut m = Model::default();
    m.put(&packet(NIM_ADD, |_| {}), Some(img(1)), 1);
    // The same tip and the same picture again (an app that refreshes every second).
    let same = m.put(
        &packet(NIM_MODIFY, |s| s.flags = NIF_ICON | NIF_TIP),
        Some(img(1)),
        1,
    );
    assert_eq!((same.outcome, same.changed), (Outcome::Modified, false));
    let tip = m.put(
        &packet(NIM_MODIFY, |s| {
            s.flags = NIF_TIP;
            s.tip = "other".into();
        }),
        None,
        1,
    );
    assert!(tip.changed);
    let pic = m.put(&packet(NIM_MODIFY, |s| s.flags = NIF_ICON), Some(img(9)), 1);
    assert!(pic.changed);
    assert_eq!(m.views()[0].image.as_ref().unwrap().rgba[0], 9);
}

#[test]
fn a_modify_without_the_icon_flag_keeps_the_picture_and_one_with_it_but_no_picture_drops_it() {
    let mut m = Model::default();
    m.put(&packet(NIM_ADD, |_| {}), Some(img(1)), 1);
    m.put(
        &packet(NIM_MODIFY, |s| {
            s.flags = NIF_TIP;
            s.tip = "x".into();
        }),
        None,
        1,
    );
    assert!(
        m.views()[0].image.is_some(),
        "NIF_TIP alone leaves the picture"
    );
    m.put(&packet(NIM_MODIFY, |s| s.flags = NIF_ICON), None, 1);
    assert!(
        m.views()[0].image.is_none(),
        "the icon was taken away or could not be read"
    );
}

#[test]
fn a_hidden_icon_is_not_listed_and_comes_back_when_shown() {
    let mut m = Model::default();
    m.put(
        &packet(NIM_ADD, |s| {
            s.flags = NIF_MESSAGE | NIF_STATE;
            s.state = NIS_HIDDEN;
            s.state_mask = NIS_HIDDEN;
        }),
        None,
        1,
    );
    assert_eq!(
        (m.visible_count(|_| true), m.len()),
        (0, 1),
        "known, not shown"
    );
    let shown = m.put(
        &packet(NIM_MODIFY, |s| {
            s.flags = NIF_STATE;
            s.state = 0;
            s.state_mask = NIS_HIDDEN;
        }),
        None,
        1,
    );
    assert!(shown.changed && m.visible_count(|_| true) == 1);
}

#[test]
fn the_version_decides_the_encoding_and_a_delete_forgets_everything_of_the_icon() {
    let mut m = Model::default();
    m.put(&packet(NIM_ADD, |_| {}), Some(img(1)), 77);
    let v = m.put(
        &packet(NIM_SETVERSION, |s| s.version_or_timeout = 4),
        None,
        0,
    );
    assert!(
        v.changed,
        "the callback encoding is part of what the popover uses"
    );
    assert_eq!(m.views()[0].version, 4);
    let d = m.put(&packet(NIM_DELETE, |_| {}), None, 0);
    assert_eq!((d.outcome, d.changed), (Outcome::Deleted, true));
    assert!(m.views().is_empty() && m.is_empty() && m.pids().is_empty());
    assert!(m.images.is_empty());
}

#[test]
fn icons_of_a_window_that_is_gone_are_removed_and_the_others_stay() {
    let mut m = Model::default();
    for (hwnd, uid) in [(10isize, 1u32), (10, 2), (20, 1)] {
        m.put(
            &packet(NIM_ADD, |s| {
                s.hwnd = hwnd;
                s.uid = uid;
            }),
            Some(img(uid as u8)),
            hwnd as u32,
        );
    }
    assert!(!m.prune(|_| true), "everything alive: nothing changed");
    assert!(m.prune(|h| h != 10));
    assert_eq!(
        m.views()
            .iter()
            .map(|v| (v.hwnd, v.uid))
            .collect::<Vec<_>>(),
        [(20, 1)]
    );
    assert_eq!(
        (m.images.len(), m.pids()),
        (1, vec![20]),
        "pictures and processes of the removed ones go too"
    );
}

#[test]
fn a_process_that_ended_takes_the_versions_it_set_for_unknown_icons_with_it() {
    let version_after_adopt = |forget: bool| {
        let mut m = Model::default();
        let set = packet(NIM_SETVERSION, |s| s.version_or_timeout = 4);
        assert_eq!(m.put(&set, None, 500).outcome, Outcome::UnknownIcon);
        if forget {
            m.remove_pid(500);
        }
        let modify = packet(NIM_MODIFY, |s| s.flags = NIF_MESSAGE | NIF_ICON);
        assert_eq!(m.put(&modify, None, 500).outcome, Outcome::Adoptable);
        assert!(m.is_empty(), "nothing is held before explorer says so");
        assert_eq!(m.adopt(&modify, Some(img(1)), 500).outcome, Outcome::Added);
        m.views()[0].version
    };
    assert_eq!(version_after_adopt(false), 4);
    assert_eq!(version_after_adopt(true), 0, "what it said went with it");
}

#[test]
fn a_process_that_ended_takes_its_icons_with_it() {
    let mut m = Model::default();
    m.put(&packet(NIM_ADD, |s| s.hwnd = 10), Some(img(1)), 500);
    m.put(&packet(NIM_ADD, |s| s.hwnd = 20), Some(img(2)), 600);
    m.put(
        &packet(NIM_ADD, |s| {
            s.hwnd = 30;
            s.uid = 9;
        }),
        Some(img(3)),
        500,
    );
    assert_eq!(m.pids(), [500, 600]);
    assert!(m.remove_pid(500));
    assert_eq!(m.views().iter().map(|v| v.hwnd).collect::<Vec<_>>(), [20]);
    assert!(!m.remove_pid(500), "nothing left of it");
    m.clear();
    assert!(m.is_empty() && m.views().is_empty());
}

#[test]
fn equal_views_compare_pictures_by_hash() {
    let mut m = Model::default();
    m.put(&packet(NIM_ADD, |_| {}), Some(img(1)), 1);
    let a = m.views();
    let b = m.views();
    assert_eq!(a, b);
    let mut c = b.clone();
    c[0].image = Some(Arc::new(Image::new(1, 1, vec![2, 2, 2, 255])));
    assert_ne!(a, c);
    assert_ne!(
        Image::new(1, 2, vec![0; 8]).hash,
        Image::new(2, 1, vec![0; 8]).hash,
        "the size is part of the hash"
    );
}
