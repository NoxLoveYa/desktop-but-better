use super::*;
use dbb_win::tray::payload::{
    parse,
    synth::{build, Spec},
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
};
use dbb_win::tray::saved::{SavedIcon, SavedSet, MAX_ICONS};

fn packet(message: u32, f: impl FnOnce(&mut Spec)) -> Packet {
    let mut s = Spec {
        message,
        hwnd: 0x40,
        uid: 1,
        ..Spec::default()
    };
    f(&mut s);
    parse(&build(&s)).unwrap()
}

fn img(v: u8) -> Arc<Image> {
    Arc::new(Image::new(2, 1, vec![v, v, v, 255, v, v, v, 255]))
}

fn model() -> Model {
    let mut m = Model::default();
    m.set_exe_resolver(|pid| (pid != 7).then(|| format!("C:\\Apps\\App{pid}.exe")));
    m
}

fn add(m: &mut Model, hwnd: isize, uid: u32, pid: u32) {
    m.apply(
        &packet(NIM_ADD, |s| {
            s.hwnd = hwnd;
            s.uid = uid;
            s.tip = "tip".into();
        }),
        Some(img(1)),
        pid,
        &|_| true,
    );
}

#[test]
fn the_saved_set_lists_what_can_be_put_back_with_its_picture_and_state() {
    let mut m = model();
    add(&mut m, 0x40, 1, 100);
    m.apply(
        &packet(NIM_SETVERSION, |s| s.version_or_timeout = 4),
        None,
        100,
        &|_| true,
    );
    // No executable known (pid 7), no process (0): nothing to check against, so nothing to put back.
    add(&mut m, 0x50, 2, 7);
    add(&mut m, 0x60, 3, 0);
    let set = m.saved_set();
    assert_eq!(set.icons.len(), 1);
    let i = &set.icons[0];
    assert_eq!(
        (
            i.hwnd,
            i.uid,
            i.pid,
            i.exe.as_str(),
            i.version,
            i.tip.as_str()
        ),
        (0x40, 1, 100, "c:\\apps\\app100.exe", 4, "tip")
    );
    assert_eq!(i.callback_msg, Spec::default().callback_msg);
    assert_eq!(i.picture.as_ref().map(|p| (p.w, p.h)), Some((2, 1)));
    assert!(
        Model::default().saved_set().icons.is_empty(),
        "no resolver, no set"
    );
}

#[test]
fn a_change_the_restore_needs_is_dirty_and_a_new_tip_is_not() {
    let mut m = model();
    assert!(!m.saved_dirty());
    add(&mut m, 0x40, 1, 100);
    assert!(m.take_saved_text().is_some(), "an icon came");
    assert!(
        !m.saved_dirty() && m.take_saved_text().is_none(),
        "taken once"
    );
    let tip = |t: &str| {
        packet(NIM_MODIFY, |s| {
            s.flags = NIF_TIP;
            s.tip = t.into();
        })
    };
    m.apply(&tip("Song 1"), None, 100, &|_| true);
    m.apply(&tip("Song 2"), None, 100, &|_| true);
    assert!(!m.saved_dirty(), "a track change is no write");
    let same = packet(NIM_MODIFY, |s| s.flags = NIF_ICON);
    m.apply(&same, Some(img(1)), 100, &|_| true);
    assert!(
        !m.saved_dirty(),
        "the same picture again (G HUB, every second)"
    );
    m.apply(&same, Some(img(9)), 100, &|_| true);
    assert!(
        !m.saved_dirty(),
        "another picture alone (an animated icon) is no write"
    );
    let no_picture = packet(NIM_MODIFY, |s| s.flags = NIF_ICON);
    m.apply(&no_picture, None, 100, &|_| true);
    assert!(m.take_saved_text().is_some(), "the picture went");
    m.apply(&same, Some(img(1)), 100, &|_| true);
    assert!(m.take_saved_text().is_some(), "a picture came");
    m.apply(
        &packet(NIM_SETVERSION, |s| s.version_or_timeout = 3),
        None,
        100,
        &|_| true,
    );
    assert!(m.take_saved_text().is_some(), "another version");
    m.apply(
        &packet(NIM_MODIFY, |s| s.flags = NIF_MESSAGE),
        None,
        100,
        &|_| true,
    );
    assert!(
        !m.saved_dirty(),
        "a modify that changes nothing the restore keeps"
    );
    m.apply(&packet(NIM_DELETE, |_| {}), None, 100, &|_| true);
    assert!(m.take_saved_text().is_some(), "the icon went");
}

#[test]
fn a_picture_that_changed_is_written_when_the_host_ends_and_only_then() {
    let mut m = model();
    add(&mut m, 0x40, 1, 100);
    assert!(m.take_saved(false).is_some());
    assert!(
        m.take_saved(true).is_none(),
        "nothing changed since the write: the end writes nothing"
    );
    let same = packet(NIM_MODIFY, |s| s.flags = NIF_ICON);
    for v in [2, 3, 4] {
        m.apply(&same, Some(img(v)), 100, &|_| true);
        assert!(m.take_saved(false).is_none(), "the host runs: no write");
    }
    let set = m.take_saved(true).expect("a picture changed").finish();
    assert_eq!(set.icons[0].picture.as_ref().unwrap().rgba[0], 4);
    assert!(m.take_saved(true).is_none(), "taken once");
    // A host that is cleared first (the setting went off) keeps the stale picture for its last write.
    m.apply(&same, Some(img(7)), 100, &|_| true);
    m.clear();
    let set = m.take_saved(false).expect("kept by the clear").finish();
    assert_eq!(set.icons[0].picture.as_ref().unwrap().rgba[0], 7);
}

fn pending(uid: u32, pid: u32) -> SavedIcon {
    let mut m = model();
    add(&mut m, 0x90 + uid as isize, uid, pid);
    m.saved_set().icons.remove(0)
}

fn uids(set: &SavedSet) -> Vec<u32> {
    set.icons.iter().map(|i| i.uid).collect()
}

#[test]
fn entries_the_pass_has_not_decided_stay_in_what_is_written_until_it_decides() {
    let mut m = model();
    let (a, b) = (pending(1, 100), pending(2, 100));
    m.carry(&[a.clone(), b.clone()]);
    assert!(!m.saved_dirty(), "the file has them already");
    // The first icon comes: the file is written with it and with the entries not decided.
    add(&mut m, 0x40, 9, 100);
    assert_eq!(uids(&m.saved_set()), [9, 1, 2]);
    let text = m.take_saved_text().expect("an icon came");
    assert_eq!(uids(&SavedSet::from_json(&text).unwrap()), [9, 1, 2]);
    // The host ends before the pass: the last write keeps them too.
    m.clear();
    assert!(m.take_saved(true).is_none(), "nothing unwritten");

    let mut m = model();
    m.carry(&[a.clone(), b.clone()]);
    add(&mut m, 0x40, 9, 100);
    m.clear();
    let text = m.take_saved_text().expect("parked by the clear");
    assert_eq!(uids(&SavedSet::from_json(&text).unwrap()), [9, 1, 2]);

    // The pass decides `a`: it leaves, and the file is written again.
    let mut m = model();
    m.carry(&[a.clone(), b.clone()]);
    m.forget_carried(&a);
    assert!(m.saved_dirty());
    assert_eq!(uids(&m.saved_set()), [2]);
    m.take_saved_text();
    m.forget_carried(&a);
    assert!(!m.saved_dirty(), "not carried: nothing changed");
    // An entry that is held now is not listed twice.
    m.restore(&b, None);
    assert_eq!(uids(&m.saved_set()), [2]);
    assert!(m.saved_dirty());
}

#[test]
fn carried_entries_never_push_the_list_past_the_bound() {
    let mut m = model();
    let many: Vec<SavedIcon> = (0..MAX_ICONS as u32 + 5).map(|u| pending(u, 100)).collect();
    m.carry(&many);
    add(&mut m, 0x40, 999, 100);
    let set = m.saved_set();
    assert_eq!(set.icons.len(), MAX_ICONS);
    assert_eq!(set.icons[0].uid, 999, "what is held comes first");
}

#[test]
fn the_draft_is_plain_data_that_finishes_without_the_model() {
    let mut m = model();
    add(&mut m, 0x40, 1, 100);
    let draft = m.saved_draft();
    drop(m);
    let set = draft.finish();
    assert_eq!(set.icons.len(), 1);
    assert_eq!(set.icons[0].exe, "c:\\apps\\app100.exe");
    assert_eq!(
        set.icons[0].picture.as_ref().map(|p| (p.w, p.h)),
        Some((2, 1))
    );
}

#[test]
fn a_process_that_ends_makes_the_set_dirty_and_a_clear_keeps_the_last_change_for_the_final_write() {
    let mut m = model();
    add(&mut m, 0x40, 1, 100);
    m.take_saved_text();
    m.remove_pid(100);
    assert!(m.saved_dirty());
    m.take_saved_text();

    // The host's setting went off: the model is cleared before the thread writes the file, which must still see the icon.
    add(&mut m, 0x40, 1, 100);
    m.clear();
    assert!(!m.saved_dirty(), "the new model starts clean");
    let text = m.take_saved_text().expect("the change was kept");
    assert_eq!(SavedSet::from_json(&text).unwrap().icons.len(), 1);
    assert!(m.take_saved_text().is_none(), "once");
    // A clear with nothing unwritten keeps nothing (the file already has what was held).
    add(&mut m, 0x40, 1, 100);
    m.take_saved_text();
    m.clear();
    assert!(m.take_saved_text().is_none());
    // Two clears in a row keep the first one's text.
    add(&mut m, 0x40, 1, 100);
    m.clear();
    m.clear();
    assert!(m.take_saved_text().is_some());
}

#[test]
fn a_restored_icon_is_listed_with_its_picture_and_is_the_app_s_own_afterwards() {
    let mut m = model();
    add(&mut m, 0x40, 1, 100);
    let saved = m.saved_set().icons.remove(0);
    m.clear();
    assert!(m.is_empty());
    assert!(m.can_restore(&saved));
    let applied = m.restore(&saved, Some(img(5)));
    assert_eq!((applied.outcome, applied.changed), (Outcome::Added, true));
    let v = m.views();
    assert_eq!(v.len(), 1);
    assert_eq!(
        (v[0].hwnd, v[0].uid, v[0].pid, v[0].tip.as_str()),
        (0x40, 1, 100, "tip")
    );
    assert_eq!(v[0].image.as_ref().unwrap().rgba[0], 5);
    assert!(m.saved_dirty());
    assert!(!m.can_restore(&saved), "held now");
    assert_eq!(m.restore(&saved, None).outcome, Outcome::UnknownIcon);
    // The app's own add afterwards is the same icon, not a second one.
    let again = m.apply(
        &packet(NIM_ADD, |s| s.tip = "again".into()),
        Some(img(6)),
        100,
        &|_| true,
    );
    assert_eq!(again.outcome, Outcome::Modified);
    assert_eq!(m.len(), 1);
    assert_eq!(m.views()[0].tip, "again");
}
