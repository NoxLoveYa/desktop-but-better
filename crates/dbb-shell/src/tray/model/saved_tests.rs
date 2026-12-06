use super::*;
use dbb_win::tray::payload::{
    parse,
    synth::{build, Spec},
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
};
use dbb_win::tray::saved::SavedSet;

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
        (0x40, 1, 100, "C:\\Apps\\App100.exe", 4, "tip")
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
    assert!(m.take_saved_text().is_some(), "another picture");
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
    m.mark_saved_dirty();
    assert!(
        m.take_saved_text().is_some(),
        "the restore pass asks for a rewrite"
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
