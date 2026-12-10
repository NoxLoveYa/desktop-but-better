use super::open::identity_of;
use super::pick::{AppCtx, Ctx, Outcome};
use super::*;
use crate::actions::{self, Step, WindowRef};
use crate::apps::EXPLORER_AUMID;

#[test]
fn the_app_menu_has_its_rows_with_their_shortcuts() {
    let app = notes(vec![win(3, "b", false)]);
    let other = notes(vec![win(9, "x", false)]);
    let m = app_menu(&app, &[other], &[]);
    assert_eq!(
        labels(&m),
        [
            "# Notes",
            "-",
            "New window",
            "-",
            "Minimise",
            "Hide others",
            "-",
            "Close window",
            "Quit app",
            "Force quit"
        ]
    );
    let shortcut = |l: &str| match item(&m, l) {
        Row::Item { shortcut, .. } => shortcut.clone(),
        _ => None,
    };
    assert_eq!(shortcut("New window").as_deref(), Some("Ctrl+N"));
    assert_eq!(shortcut("Minimise").as_deref(), Some("Win+↓"));
    assert_eq!(shortcut("Close window").as_deref(), Some("Alt+F4"));
    assert_eq!(shortcut("Quit app"), None);
    assert!(is_enabled(&m, "Hide others"));
}

#[test]
fn the_app_menu_greys_rows_that_cannot_act() {
    // No other app with a visible window: nothing to hide. No image or AUMID: no way to start it again.
    let nameless = AppRef {
        aumid: None,
        image_path: None,
        name: None,
        windows: vec![win(3, "b", false)],
    };
    let hidden = notes(vec![win(9, "x", true)]);
    let m = app_menu(&nameless, &[hidden], &[]);
    assert!(!is_enabled(&m, "Hide others"));
    assert!(!is_enabled(&m, "New window"));
    assert_eq!(labels(&m)[0], "# App");
}

#[test]
fn minimise_and_close_window_act_on_the_front_window_only() {
    let app = notes(vec![win(3, "b", false), win(2, "a", false)]);
    let others = vec![notes(vec![win(9, "x", false), win(8, "y", true)])];
    let ctx = Ctx::App(AppCtx {
        app: app.clone(),
        others,
        window: Some(2),
        jump: JumpCtx::default(),
    });
    let m = app_menu(&app, &[], &[]);
    let s = Settings::default();
    let pick = |l: &str| resolve(id_of(&m, l), &ctx, &s);
    assert_eq!(pick("Minimise"), Outcome::Steps(vec![Step::Minimise(2)]));
    assert_eq!(pick("Close window"), Outcome::Steps(vec![Step::Close(2)]));
    assert_eq!(
        pick("Quit app"),
        Outcome::Steps(vec![Step::Close(3), Step::Close(2)])
    );
    assert_eq!(pick("Hide others"), Outcome::Steps(vec![Step::Minimise(9)]));
    assert_eq!(
        pick("New window"),
        Outcome::Steps(vec![Step::NewWindow {
            aumid: app.aumid.clone(),
            image_path: app.image_path.clone(),
            fallback: actions::Launch::Path {
                path: r"C:\n\notes.exe".into(),
                args: None
            }
        }])
    );
}

#[test]
fn a_running_unpinned_app_with_two_windows() {
    let app = notes(vec![win(3, "b.txt", false), win(2, "a.txt", true)]);
    let m = dock_icon_menu(&app, 3, &[], &JumpList::default());
    assert_eq!(
        labels(&m),
        [
            "b.txt",
            "a.txt",
            "-",
            "New window",
            "Pin to dock",
            "Show in Explorer",
            "-",
            "Close all windows",
            "Quit",
            "Force quit"
        ]
    );
    assert!(is_checked(&m, "b.txt"));
    assert!(!is_checked(&m, "a.txt"));
}

#[test]
fn a_pinned_app_offers_unpin_not_pin() {
    let app = notes(vec![win(3, "b.txt", false)]);
    let m = dock_icon_menu(&app, 0, &[pin()], &JumpList::default());
    let l = labels(&m);
    assert!(
        l.contains(&"Unpin from dock".to_string()) && !l.contains(&"Pin to dock".to_string()),
        "{l:?}"
    );
    assert!(
        !is_checked(&m, "b.txt"),
        "no check when the foreground is another app"
    );
}

#[test]
fn a_pinned_app_that_is_not_running_has_no_window_list_and_cannot_be_closed() {
    let app = notes(Vec::new());
    let m = dock_icon_menu(&app, 0, &[pin()], &JumpList::default());
    assert_eq!(
        labels(&m),
        ["New window", "Unpin from dock", "Show in Explorer"]
    );
}

#[test]
fn an_app_with_nothing_to_start_or_pin_still_lists_and_closes_its_windows() {
    let anon = AppRef {
        aumid: None,
        image_path: None,
        name: Some("Tool".into()),
        windows: vec![win(3, "", false)],
    };
    let m = dock_icon_menu(&anon, 3, &[], &JumpList::default());
    assert_eq!(
        labels(&m),
        ["Tool", "-", "Close all windows", "Quit", "Force quit"],
        "an untitled window shows the app name"
    );
}

#[test]
fn force_quit_is_hidden_for_explorer_and_for_an_app_that_is_not_running() {
    let explorer = AppRef {
        aumid: Some(EXPLORER_AUMID.into()),
        image_path: Some(r"C:\Windows\explorer.exe".into()),
        name: Some("Finder".into()),
        windows: vec![win(3, r"C:\", false)],
    };
    let dock = labels(&dock_icon_menu(&explorer, 3, &[], &JumpList::default()));
    assert_eq!(dock.last().map(String::as_str), Some("Quit"), "{dock:?}");
    assert!(!labels(&app_menu(&explorer, &[], &[])).contains(&"Force quit".to_string()));
    assert!(!labels(&dock_icon_menu(
        &notes(Vec::new()),
        0,
        &[pin()],
        &JumpList::default()
    ))
    .contains(&"Force quit".to_string()));
}

#[test]
fn a_uwp_app_is_pinned_by_aumid_and_has_no_image_to_show() {
    let (aumid, path) = identity_of(
        Some("Pkg_x!App".into()),
        Some(r"C:\Windows\System32\ApplicationFrameHost.exe".into()),
    );
    assert_eq!((aumid.as_deref(), path), (Some("Pkg_x!App"), None));
    let (aumid, path) = identity_of(Some("Vendor.App".into()), Some(r"C:\a.exe".into()));
    assert_eq!(
        (aumid.as_deref(), path.as_deref()),
        (Some("Vendor.App"), Some(r"C:\a.exe"))
    );
    assert_eq!(identity_of(Some(String::new()), None), (None, None));
    let uwp = AppRef {
        aumid,
        image_path: None,
        name: Some("X".into()),
        windows: vec![win(1, "t", false)],
    };
    assert!(!labels(&dock_icon_menu(&uwp, 1, &[], &JumpList::default()))
        .contains(&"Show in Explorer".to_string()));
}

#[test]
fn dock_icon_picks() {
    let app = notes(vec![win(3, "b.txt", false), win(2, "a.txt", true)]);
    let ctx = Ctx::Dock(AppCtx {
        app: app.clone(),
        others: Vec::new(),
        window: None,
        jump: JumpCtx::default(),
    });
    let s = Settings::default();
    let m = dock_icon_menu(&app, 3, &s.dock.pinned, &JumpList::default());
    let pick = |l: &str| resolve(id_of(&m, l), &ctx, &s);
    assert_eq!(
        pick("b.txt"),
        Outcome::Steps(vec![Step::Activate {
            hwnd: 3,
            restore: false
        }])
    );
    assert_eq!(
        pick("a.txt"),
        Outcome::Steps(vec![Step::Activate {
            hwnd: 2,
            restore: true
        }])
    );
    assert_eq!(
        pick("Close all windows"),
        Outcome::Steps(vec![Step::Close(3), Step::Close(2)])
    );
    assert_eq!(
        pick("Quit"),
        Outcome::Steps(vec![Step::Close(3), Step::Close(2)])
    );
    assert_eq!(
        pick("Force quit"),
        Outcome::Steps(vec![Step::ForceQuit(vec![3, 2])])
    );
    assert_eq!(
        pick("Show in Explorer"),
        Outcome::Steps(vec![Step::Reveal(r"C:\n\notes.exe".into())])
    );
    assert_eq!(
        pick("Pin to dock"),
        Outcome::Steps(vec![Step::Pin(app.clone())])
    );
    // With the pin in the settings, the same app unpins.
    let pinned = settings_with_pin();
    let m = dock_icon_menu(&app, 3, &pinned.dock.pinned, &JumpList::default());
    assert_eq!(
        resolve(id_of(&m, "Unpin from dock"), &ctx, &pinned),
        Outcome::Steps(vec![Step::Unpin(app)])
    );
    // A window row past the end (the list changed) does nothing.
    assert_eq!(resolve(Cmd::Window(5).id(), &ctx, &s), Outcome::None);
}

#[test]
fn long_window_lists_and_titles_are_cut() {
    let windows: Vec<WindowRef> = (0..30)
        .map(|i| win(i + 1, &"t".repeat(100), false))
        .collect();
    let m = dock_icon_menu(&notes(windows), 0, &[], &JumpList::default());
    let rows = labels(&m);
    assert_eq!(
        rows.iter().take_while(|l| *l != "-").count(),
        MAX_WINDOW_ROWS
    );
    assert_eq!(rows[0].chars().count(), MAX_TITLE_CHARS);
    assert!(rows[0].ends_with('…'));
    assert_eq!(clip("a\nb\t c ", 10), "a b  c");
    assert_eq!(clip("abc", 3), "abc");
}
