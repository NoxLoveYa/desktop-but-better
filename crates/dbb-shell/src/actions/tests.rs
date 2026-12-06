use super::*;

fn win(hwnd: isize, title: &str, minimised: bool) -> WindowRef {
    WindowRef {
        hwnd,
        title: title.into(),
        minimised,
    }
}

fn app(aumid: Option<&str>, path: Option<&str>, windows: Vec<WindowRef>) -> AppRef {
    AppRef {
        aumid: aumid.map(Into::into),
        image_path: path.map(Into::into),
        name: Some("Notes".into()),
        windows,
    }
}

fn notes() -> AppRef {
    app(
        None,
        Some(r"C:\n\notes.exe"),
        vec![
            win(3, "b.txt", false),
            win(2, "a.txt", true),
            win(1, "", false),
        ],
    )
}

#[test]
fn minimise_takes_the_visible_windows_of_this_app() {
    assert_eq!(
        plan(&Action::Minimise, &notes(), &[], &[]),
        [Step::Minimise(3), Step::Minimise(1)]
    );
}

#[test]
fn hide_others_takes_every_visible_window_of_the_other_apps_and_none_of_this_one() {
    let other = app(
        None,
        Some(r"C:\o.exe"),
        vec![win(10, "x", false), win(11, "y", true)],
    );
    let third = app(Some("T!A"), None, vec![win(20, "z", false)]);
    assert_eq!(
        plan(&Action::HideOthers, &notes(), &[other, third], &[]),
        [Step::Minimise(10), Step::Minimise(20)]
    );
    assert!(plan(&Action::HideOthers, &notes(), &[], &[]).is_empty());
}

#[test]
fn close_window_is_the_front_window_and_close_all_is_every_window() {
    assert_eq!(
        plan(&Action::CloseWindow, &notes(), &[], &[]),
        [Step::Close(3)]
    );
    let all = [Step::Close(3), Step::Close(2), Step::Close(1)];
    assert_eq!(plan(&Action::CloseAllWindows, &notes(), &[], &[]), all);
    assert_eq!(plan(&Action::QuitApp, &notes(), &[], &[]), all);
    let none = app(None, Some("p"), Vec::new());
    assert!(plan(&Action::CloseWindow, &none, &[], &[]).is_empty());
    assert!(plan(&Action::QuitApp, &none, &[], &[]).is_empty());
}

#[test]
fn force_quit_takes_every_window_of_a_running_app_but_never_explorer() {
    assert_eq!(
        plan(&Action::ForceQuit, &notes(), &[], &[]),
        [Step::ForceQuit(vec![3, 2, 1])]
    );
    assert!(plan(
        &Action::ForceQuit,
        &app(None, Some(r"C:\n\notes.exe"), Vec::new()),
        &[],
        &[]
    )
    .is_empty());
    let explorer = app(
        Some("Microsoft.Windows.Explorer"),
        Some(r"C:\Windows\explorer.exe"),
        vec![win(1, "C:\\", false)],
    );
    assert!(plan(&Action::ForceQuit, &explorer, &[], &[]).is_empty());
    let by_image = app(
        None,
        Some(r"C:\Windows\explorer.exe"),
        vec![win(1, "C:\\", false)],
    );
    assert!(plan(&Action::ForceQuit, &by_image, &[], &[]).is_empty());
}

#[test]
fn new_window_prefers_the_pin_then_the_aumid_then_the_image() {
    let pinned = Pin {
        path: Some(r"C:\n\notes.exe".into()),
        args: Some("--new".into()),
        ..Pin::default()
    };
    // The step carries the app's identity for the jump list lookup; `fallback` is the launch of before.
    let new_window = |app: &AppRef, fallback: Launch| Step::NewWindow {
        aumid: app.aumid.clone(),
        image_path: app.image_path.clone(),
        fallback,
    };
    assert_eq!(
        plan(&Action::NewWindow, &notes(), &[], &[pinned]),
        [new_window(
            &notes(),
            Launch::Path {
                path: r"C:\n\notes.exe".into(),
                args: Some("--new".into())
            }
        )]
    );
    let uwp = app(
        Some("Pkg!App"),
        Some(r"C:\Program Files\WindowsApps\a.exe"),
        vec![win(1, "t", false)],
    );
    assert_eq!(
        plan(&Action::NewWindow, &uwp, &[], &[]),
        [new_window(&uwp, Launch::AppsFolder("Pkg!App".into()))]
    );
    assert_eq!(
        plan(&Action::NewWindow, &notes(), &[], &[]),
        [new_window(
            &notes(),
            Launch::Path {
                path: r"C:\n\notes.exe".into(),
                args: None
            }
        )]
    );
    // A pin by AUMID only starts through the apps folder, whatever the window's image says.
    let aumid_pin = Pin {
        aumid: Some("Pkg!App".into()),
        ..Pin::default()
    };
    assert_eq!(
        plan(&Action::NewWindow, &uwp, &[], &[aumid_pin]),
        [new_window(&uwp, Launch::AppsFolder("Pkg!App".into()))]
    );
    assert!(plan(&Action::NewWindow, &app(None, None, Vec::new()), &[], &[]).is_empty());
}

#[test]
fn show_in_explorer_needs_a_file() {
    assert_eq!(
        plan(&Action::ShowInExplorer, &notes(), &[], &[]),
        [Step::Reveal(r"C:\n\notes.exe".into())]
    );
    let uwp = app(Some("Pkg!App"), None, Vec::new());
    assert!(plan(&Action::ShowInExplorer, &uwp, &[], &[]).is_empty());
    let pin = Pin {
        aumid: Some("Pkg!App".into()),
        path: Some(r"C:\p\p.lnk".into()),
        ..Pin::default()
    };
    assert_eq!(
        plan(&Action::ShowInExplorer, &uwp, &[], &[pin]),
        [Step::Reveal(r"C:\p\p.lnk".into())]
    );
}

#[test]
fn pin_and_unpin_depend_on_whether_the_app_is_pinned() {
    let a = notes();
    let pin = Pin {
        path: Some(r"c:\N\NOTES.exe".into()),
        ..Pin::default()
    };
    assert_eq!(plan(&Action::Pin, &a, &[], &[]), [Step::Pin(a.clone())]);
    assert!(plan(&Action::Pin, &a, &[], std::slice::from_ref(&pin)).is_empty());
    assert!(plan(&Action::Unpin, &a, &[], &[]).is_empty());
    assert_eq!(plan(&Action::Unpin, &a, &[], &[pin]), [Step::Unpin(a)]);
    // No identity, nothing to pin.
    assert!(plan(&Action::Pin, &app(None, None, Vec::new()), &[], &[]).is_empty());
}

#[test]
fn activate_restores_only_a_minimised_window() {
    assert_eq!(
        plan(&Action::ActivateWindow(2), &notes(), &[], &[]),
        [Step::Activate {
            hwnd: 2,
            restore: true
        }]
    );
    assert_eq!(
        plan(&Action::ActivateWindow(3), &notes(), &[], &[]),
        [Step::Activate {
            hwnd: 3,
            restore: false
        }]
    );
}

#[test]
fn window_list_checks_the_foreground_window_and_names_untitled_ones_after_the_app() {
    let rows = window_rows(&notes(), 3);
    assert_eq!(
        rows.iter().map(|r| r.active).collect::<Vec<_>>(),
        [true, false, false]
    );
    assert_eq!(
        rows.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(),
        ["b.txt", "a.txt", "Notes"]
    );
    assert!(window_rows(&notes(), 99).iter().all(|r| !r.active));
}
