use std::cell::Cell;

use super::*;
use crate::apps::WindowInfo;

fn id() -> AppId {
    AppId::Path("c:\\a.exe".into())
}

fn app(hwnds: &[Hwnd]) -> AppInfo {
    AppInfo {
        id: id(),
        windows: hwnds
            .iter()
            .map(|&hwnd| WindowInfo {
                hwnd,
                title: String::new(),
                monitor: String::new(),
                minimized: false,
                attention: false,
                foreground: false,
                opened: 0,
            })
            .collect(),
        foreground: false,
        attention: false,
        starting: false,
    }
}

fn live(hwnd: Hwnd, minimized: bool) -> LiveWindow {
    LiveWindow { hwnd, minimized }
}

#[test]
fn a_snapshot_has_the_windows_in_the_order_given_with_their_titles_and_flags() {
    let s = Snapshot::with_titles(
        "Editor",
        id(),
        None,
        &[live(3, false), live(1, true)],
        Some(3),
        |h| format!("  title {h} "),
    );
    assert_eq!(s.app, Some(id()));
    assert_eq!(s.front, Some(3));
    assert_eq!(
        s.windows
            .iter()
            .map(|c| (c.hwnd, c.title.as_str(), c.minimized))
            .collect::<Vec<_>>(),
        [(3, "title 3", false), (1, "title 1", true)]
    );
}

#[test]
fn a_window_without_a_title_is_shown_under_the_name_of_the_icon() {
    let s = Snapshot::with_titles("Editor", id(), None, &[live(1, false)], None, |_| {
        " ".into()
    });
    assert_eq!(s.windows[0].title, "Editor");
    assert_eq!(title_or("Doc".into(), "Editor"), "Doc");
}

#[test]
fn nothing_is_asked_of_the_popup_host_while_no_list_is_open() {
    set_open(None);
    let woke = Cell::new(false);
    assert!(!update_with(|_| Some(app(&[1])), || woke.set(true)));
    assert!(!woke.get());
    assert_eq!(take_update(), None);
}

#[test]
fn an_open_list_is_told_the_windows_of_its_app_and_the_host_is_woken() {
    set_open(Some(id()));
    let woke = Cell::new(false);
    assert!(update_with(
        |asked| {
            assert_eq!(asked, &id(), "the model is asked for the app of the list");
            Some(app(&[1, 2]))
        },
        || woke.set(true)
    ));
    assert!(woke.get());
    let got = take_update().expect("an update").expect("the app is there");
    assert_eq!(got.windows.len(), 2);
    assert_eq!(take_update(), None, "taken once");
}

#[test]
fn an_app_that_is_gone_is_an_update_with_no_app() {
    set_open(Some(id()));
    assert!(update_with(|_| None, || {}));
    assert_eq!(take_update(), Some(None));
}

#[test]
fn opening_another_list_or_closing_forgets_the_update_that_was_not_taken() {
    set_open(Some(id()));
    update_with(|_| Some(app(&[1])), || {});
    set_open(Some(id()));
    assert_eq!(take_update(), None);
    update_with(|_| Some(app(&[1])), || {});
    set_open(None);
    assert_eq!(take_update(), None);
    assert!(!update_with(|_| Some(app(&[1])), || {}));
}
