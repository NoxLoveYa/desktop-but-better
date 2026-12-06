use super::*;

fn win(hwnd: isize, title: &str, minimised: bool) -> WindowRef {
    WindowRef {
        hwnd,
        title: title.into(),
        minimised,
    }
}

fn notes(windows: Vec<WindowRef>) -> AppRef {
    AppRef {
        aumid: None,
        image_path: Some(r"C:\n\notes.exe".into()),
        name: Some("Notes".into()),
        windows,
    }
}

fn labels(m: &MenuModel) -> Vec<String> {
    m.rows
        .iter()
        .map(|r| match r {
            Row::Item { label, .. } => label.clone(),
            Row::Header(h) => format!("# {h}"),
            Row::Separator => "-".into(),
        })
        .collect()
}

fn item<'a>(m: &'a MenuModel, label: &str) -> &'a Row {
    m.rows
        .iter()
        .find(|r| matches!(r, Row::Item { label: l, .. } if l == label))
        .unwrap_or_else(|| panic!("no row {label}"))
}

fn id_of(m: &MenuModel, label: &str) -> u32 {
    match item(m, label) {
        Row::Item { id, .. } => *id,
        _ => unreachable!(),
    }
}

fn is_checked(m: &MenuModel, label: &str) -> bool {
    matches!(item(m, label), Row::Item { check: true, .. })
}

fn is_enabled(m: &MenuModel, label: &str) -> bool {
    matches!(item(m, label), Row::Item { enabled: true, .. })
}

fn sub<'a>(m: &'a MenuModel, label: &str) -> &'a MenuModel {
    match item(m, label) {
        Row::Item {
            submenu: Some(s), ..
        } => s,
        _ => panic!("{label} has no submenu"),
    }
}

/// Every id a menu reports (rows that open a submenu report none), submenus included.
fn ids(m: &MenuModel) -> Vec<u32> {
    let mut out = Vec::new();
    for r in &m.rows {
        if let Row::Item { id, submenu, .. } = r {
            match submenu {
                Some(s) => out.extend(ids(s)),
                None => out.push(*id),
            }
        }
    }
    out
}

fn pin() -> Pin {
    Pin {
        path: Some(r"c:\n\NOTES.exe".into()),
        ..Pin::default()
    }
}

fn settings_with_pin() -> Settings {
    let mut s = Settings::default();
    s.dock.pinned.push(pin());
    s
}

#[test]
fn ids_round_trip_and_stay_apart() {
    let mut all = vec![
        Cmd::Magnification,
        Cmd::Refraction,
        Cmd::HideAutomatically,
        Cmd::StartButton,
        Cmd::Restart,
        Cmd::Quit,
        Cmd::About,
        Cmd::RevealTaskbar,
    ];
    all.extend(Page::ALL.map(Cmd::OpenSettings));
    all.extend((0..PRESETS.len()).map(Cmd::Preset));
    all.extend((0..SCHEMES.len()).map(Cmd::Scheme));
    all.extend(AppCmd::ALL.map(Cmd::App));
    all.extend((0..MAX_WINDOW_ROWS).map(Cmd::Window));
    let mut seen = Vec::new();
    for c in all {
        assert_eq!(Cmd::from_id(c.id()), Some(c), "{c:?}");
        assert!(!seen.contains(&c.id()), "{c:?} shares an id");
        seen.push(c.id());
    }
    assert_eq!(Cmd::from_id(0), None);
    assert_eq!(Cmd::from_id(ID_WINDOW + MAX_WINDOW_ROWS as u32), None);
    assert_eq!(Cmd::from_id(ID_PRESET + PRESETS.len() as u32), None);
}

#[test]
fn every_id_of_every_menu_is_a_known_command_and_unique() {
    let app = notes(vec![win(3, "b", false), win(2, "a", true)]);
    let pins = vec![pin()];
    let menus = [
        dbb_menu(),
        app_menu(
            &app,
            std::slice::from_ref(&notes(vec![win(9, "x", false)])),
            &pins,
        ),
        dock_icon_menu(&app, 3, &pins),
        dock_icon_menu(&app, 3, &[]),
        dock_empty_menu(&Settings::default()),
    ];
    for m in &menus {
        let mut seen = ids(m);
        assert!(seen.iter().all(|i| Cmd::from_id(*i).is_some()), "{seen:?}");
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), ids(m).len(), "ids repeat in {:?}", labels(m));
    }
}

#[test]
fn the_dbb_menu_has_the_rows_of_the_plan_and_none_of_later_milestones() {
    let m = dbb_menu();
    assert_eq!(
        labels(&m),
        [
            "About",
            "-",
            "Appearance…",
            "Settings…",
            "Show Windows taskbar",
            "-",
            "Restart dbb",
            "Quit dbb"
        ]
    );
    assert!(
        matches!(
            item(&m, "About"),
            Row::Item {
                submenu: None,
                enabled: true,
                ..
            }
        ),
        "a plain row: the popover has the details"
    );
}

fn built_dbb_menu(guarded: bool) -> MenuModel {
    let anchor = Anchor::Below(crate::bar::Rect {
        left: 0,
        top: 0,
        right: 10,
        bottom: 10,
    });
    build(Pending::Dbb { anchor }, &Settings::default(), None, guarded)
        .expect("the dbb menu always builds")
        .model
}

#[test]
fn show_windows_taskbar_is_in_the_menu_with_a_guard_and_gone_without_one() {
    let with = built_dbb_menu(true);
    assert_eq!(labels(&with), labels(&dbb_menu()));
    assert!(labels(&with).contains(&"Show Windows taskbar".to_string()));
    // Standalone: no row, and no stray separator where it was (it shares the Settings group).
    let without = built_dbb_menu(false);
    assert_eq!(
        labels(&without),
        [
            "About",
            "-",
            "Appearance…",
            "Settings…",
            "-",
            "Restart dbb",
            "Quit dbb"
        ]
    );
}

#[test]
fn only_the_dbb_menus_about_row_hands_the_foreground_to_the_next_popup() {
    let anchor = Anchor::Below(crate::bar::Rect {
        left: 0,
        top: 0,
        right: 10,
        bottom: 10,
    });
    let dbb = build(Pending::Dbb { anchor }, &Settings::default(), None, true)
        .expect("the dbb menu always builds");
    assert_eq!(dbb.hands_over(), Some(id_of(&dbb.model, "About")));
    let empty = build(
        Pending::DockEmpty { anchor },
        &Settings::default(),
        None,
        true,
    )
    .expect("the dock menu always builds");
    assert_eq!(empty.hands_over(), None);
}

#[test]
fn picking_show_windows_taskbar_asks_the_guard_and_only_in_the_dbb_menu() {
    let m = dbb_menu();
    let s = Settings::default();
    assert_eq!(
        resolve(id_of(&m, "Show Windows taskbar"), &Ctx::Dbb, &s),
        Outcome::RevealTaskbar
    );
    assert_eq!(
        resolve(Cmd::RevealTaskbar.id(), &Ctx::DockEmpty, &s),
        Outcome::None
    );
}

#[test]
fn dbb_menu_picks() {
    let m = dbb_menu();
    let s = Settings::default();
    let pick = |label: &str| resolve(id_of(&m, label), &Ctx::Dbb, &s);
    assert_eq!(pick("Settings…"), Outcome::OpenSettings(Page::General));
    assert_eq!(pick("Appearance…"), Outcome::OpenSettings(Page::Appearance));
    assert_eq!(pick("Restart dbb"), Outcome::Restart);
    assert_eq!(pick("Quit dbb"), Outcome::Quit);
    assert_eq!(
        pick("About"),
        Outcome::About,
        "the popover, not the settings window's About page"
    );
    // About, Restart and Quit mean nothing in another menu.
    assert_eq!(resolve(Cmd::Quit.id(), &Ctx::DockEmpty, &s), Outcome::None);
    assert_eq!(resolve(Cmd::About.id(), &Ctx::DockEmpty, &s), Outcome::None);
}

#[test]
fn picking_about_asks_for_the_popover_under_the_monogram_the_menu_came_from() {
    let item = crate::bar::Rect {
        left: 8,
        top: 4,
        right: 40,
        bottom: 30,
    };
    let anchor = Anchor::Below(item);
    // The request that opens the dbb menu keeps its anchor; the pick later uses it (no app window in a test: nothing is posted).
    submit(Pending::Dbb { anchor });
    assert!(matches!(take_pending(), Some(Pending::Dbb { .. })));
    perform(Outcome::About);
    assert_eq!(
        popover::take_pending(),
        Some(popover::Request::About { anchor })
    );
    assert_eq!(popover::take_pending(), None);
}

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
        Outcome::Steps(vec![Step::Launch(actions::Launch::Path {
            path: r"C:\n\notes.exe".into(),
            args: None
        })])
    );
}

#[test]
fn a_running_unpinned_app_with_two_windows() {
    let app = notes(vec![win(3, "b.txt", false), win(2, "a.txt", true)]);
    let m = dock_icon_menu(&app, 3, &[]);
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
    let m = dock_icon_menu(&app, 0, &[pin()]);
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
    let m = dock_icon_menu(&app, 0, &[pin()]);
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
    let m = dock_icon_menu(&anon, 3, &[]);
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
    let dock = labels(&dock_icon_menu(&explorer, 3, &[]));
    assert_eq!(dock.last().map(String::as_str), Some("Quit"), "{dock:?}");
    assert!(!labels(&app_menu(&explorer, &[], &[])).contains(&"Force quit".to_string()));
    assert!(!labels(&dock_icon_menu(&notes(Vec::new()), 0, &[pin()]))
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
    assert!(!labels(&dock_icon_menu(&uwp, 1, &[])).contains(&"Show in Explorer".to_string()));
}

#[test]
fn dock_icon_picks() {
    let app = notes(vec![win(3, "b.txt", false), win(2, "a.txt", true)]);
    let ctx = Ctx::Dock(AppCtx {
        app: app.clone(),
        others: Vec::new(),
        window: None,
    });
    let s = Settings::default();
    let m = dock_icon_menu(&app, 3, &s.dock.pinned);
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
    let m = dock_icon_menu(&app, 3, &pinned.dock.pinned);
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
    let m = dock_icon_menu(&notes(windows), 0, &[]);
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

#[test]
fn the_empty_dock_menu_shows_the_current_settings() {
    let mut s = Settings::default();
    s.glass.appearance = 0.5;
    s.glass.scheme = Scheme::Dark;
    s.dock.hover_effect = HoverEffect::Magnify;
    let m = dock_empty_menu(&s);
    assert_eq!(
        labels(&m),
        [
            "Magnification",
            "Refraction",
            "Appearance",
            "Light/dark",
            "Hide automatically",
            "Start button",
            "-",
            "Dock settings…"
        ]
    );
    assert!(is_checked(&m, "Magnification"));
    assert!(!is_checked(&m, "Start button"), "off by default");
    s.dock.start_button = true;
    assert!(is_checked(&dock_empty_menu(&s), "Start button"));
    s.dock.start_button = false;
    assert!(!is_checked(&m, "Refraction"), "option B is the default");
    assert!(
        !is_checked(&m, "Hide automatically"),
        "the strip is reserved by default"
    );
    s.dock.space = DockSpace::Autohide;
    assert!(is_checked(&dock_empty_menu(&s), "Hide automatically"));
    s.dock.space = DockSpace::Overlay;
    assert!(
        !is_checked(&dock_empty_menu(&s), "Hide automatically"),
        "overlay is not auto-hide"
    );
    s.dock.space = DockSpace::Reserve;
    s.glass.mode = GlassMode::Refraction;
    assert!(is_checked(&dock_empty_menu(&s), "Refraction"));
    s.glass.mode = GlassMode::Dwm;
    let appearance = sub(&m, "Appearance");
    assert_eq!(
        labels(appearance),
        [
            "Clear",
            "Light frost",
            "Medium frost",
            "Heavy frost",
            "Frosted"
        ]
    );
    assert_eq!(PRESETS.map(|(v, _)| v), [0.0, 0.25, 0.5, 0.75, 1.0]);
    let checked: Vec<_> = labels(appearance)
        .into_iter()
        .filter(|l| is_checked(appearance, l))
        .collect();
    assert_eq!(checked, ["Medium frost"]);
    let scheme = sub(&m, "Light/dark");
    assert_eq!(labels(scheme), ["Auto", "Light", "Dark"]);
    assert!(
        is_checked(scheme, "Dark") && !is_checked(scheme, "Auto") && !is_checked(scheme, "Light")
    );
    // A value between the presets (set in the settings window) checks none.
    s.glass.appearance = 0.4;
    s.dock.hover_effect = HoverEffect::None;
    let m = dock_empty_menu(&s);
    assert!(!is_checked(&m, "Magnification"));
    assert!(labels(sub(&m, "Appearance"))
        .iter()
        .all(|l| !is_checked(sub(&m, "Appearance"), l)));
}

#[test]
fn the_empty_dock_menu_picks_become_settings_edits() {
    let mut s = Settings::default();
    let m = dock_empty_menu(&s);
    let pick = |s: &Settings, m: &MenuModel, sub_label: Option<&str>, l: &str| {
        let menu = sub_label.map_or(m, |n| sub(m, n));
        resolve(id_of(menu, l), &Ctx::DockEmpty, s)
    };
    assert_eq!(
        pick(&s, &m, Some("Appearance"), "Heavy frost"),
        Outcome::Edit(Edit::Appearance(0.75))
    );
    assert_eq!(
        pick(&s, &m, Some("Light/dark"), "Light"),
        Outcome::Edit(Edit::Scheme(Scheme::Light))
    );
    assert_eq!(
        pick(&s, &m, None, "Dock settings…"),
        Outcome::OpenSettings(Page::Dock)
    );
    // Magnification toggles magnify <-> none.
    s.dock.hover_effect = HoverEffect::Magnify;
    assert_eq!(
        pick(&s, &m, None, "Magnification"),
        Outcome::Edit(Edit::HoverEffect(HoverEffect::None))
    );
    s.dock.hover_effect = HoverEffect::Lift;
    assert_eq!(
        pick(&s, &m, None, "Magnification"),
        Outcome::Edit(Edit::HoverEffect(HoverEffect::Magnify))
    );
    // Refraction toggles dwm <-> refraction.
    assert_eq!(
        pick(&s, &m, None, "Refraction"),
        Outcome::Edit(Edit::GlassMode(GlassMode::Refraction))
    );
    s.glass.mode = GlassMode::Refraction;
    assert_eq!(
        pick(&s, &m, None, "Refraction"),
        Outcome::Edit(Edit::GlassMode(GlassMode::Dwm))
    );
}

#[test]
fn hide_automatically_toggles_autohide_and_reserve_and_writes_only_dock_space() {
    let mut s = Settings::default();
    let m = dock_empty_menu(&s);
    let pick = |s: &Settings| resolve(id_of(&m, "Hide automatically"), &Ctx::DockEmpty, s);
    assert_eq!(
        pick(&s),
        Outcome::Edit(Edit::DockSpace(DockSpace::Autohide))
    );
    s.dock.space = DockSpace::Autohide;
    assert_eq!(pick(&s), Outcome::Edit(Edit::DockSpace(DockSpace::Reserve)));
    s.dock.space = DockSpace::Overlay;
    assert_eq!(
        pick(&s),
        Outcome::Edit(Edit::DockSpace(DockSpace::Autohide)),
        "from overlay the row turns it on"
    );
    // Only the dock's own menu has the row.
    assert_eq!(
        resolve(Cmd::HideAutomatically.id(), &Ctx::Dbb, &s),
        Outcome::None
    );
    let mut s = Settings::default();
    let before = s.clone();
    apply_edit(&Edit::DockSpace(DockSpace::Autohide), &mut s);
    assert_eq!(s.dock.space, DockSpace::Autohide);
    apply_edit(&Edit::DockSpace(DockSpace::Reserve), &mut s);
    assert_eq!(s, before);
}

#[test]
fn the_start_button_row_toggles_dock_start_button_and_writes_only_that() {
    let mut s = Settings::default();
    let m = dock_empty_menu(&s);
    let pick = |s: &Settings| resolve(id_of(&m, "Start button"), &Ctx::DockEmpty, s);
    assert_eq!(pick(&s), Outcome::Edit(Edit::StartButton(true)));
    s.dock.start_button = true;
    assert_eq!(pick(&s), Outcome::Edit(Edit::StartButton(false)));
    // Only the dock's own menu has the row.
    assert_eq!(resolve(Cmd::StartButton.id(), &Ctx::Dbb, &s), Outcome::None);
    let mut t = Settings::default();
    let before = t.clone();
    apply_edit(&Edit::StartButton(true), &mut t);
    assert!(t.dock.start_button);
    assert_eq!(dbb_config::changed_keys(&before, &t), ["dock.start_button"]);
    apply_edit(&Edit::StartButton(false), &mut t);
    assert_eq!(t, before);
}

#[test]
fn the_refraction_row_writes_glass_mode_and_nothing_else() {
    let mut s = Settings::default();
    let before = s.clone();
    apply_edit(&Edit::GlassMode(GlassMode::Refraction), &mut s);
    assert_eq!(s.glass.mode, GlassMode::Refraction);
    apply_edit(&Edit::GlassMode(GlassMode::Dwm), &mut s);
    assert_eq!(s, before, "toggling back leaves the settings as they were");
}

#[test]
fn edits_change_only_their_key() {
    let mut s = Settings::default();
    let before = s.clone();
    apply_edit(&Edit::Appearance(0.25), &mut s);
    apply_edit(&Edit::Scheme(Scheme::Light), &mut s);
    apply_edit(&Edit::HoverEffect(HoverEffect::None), &mut s);
    assert_eq!(
        (s.glass.appearance, s.glass.scheme, s.dock.hover_effect),
        (0.25, Scheme::Light, HoverEffect::None)
    );
    s.glass.appearance = before.glass.appearance;
    s.glass.scheme = before.glass.scheme;
    s.dock.hover_effect = before.dock.hover_effect;
    assert_eq!(s, before);
}

#[test]
fn the_settings_exe_sits_next_to_the_shell() {
    assert_eq!(
        settings_exe(Path::new(r"C:\dbb\dbb-shell.exe")),
        PathBuf::from(r"C:\dbb\dbb-settings.exe")
    );
    assert_eq!(Page::Dock.arg(), "dock");
}

#[test]
fn app_refs_put_the_asked_window_first_and_keep_minimised_state() {
    let info = AppInfo {
        id: AppId::Path(r"c:\n\notes.exe".into()),
        windows: vec![
            crate::apps::WindowInfo {
                hwnd: 3,
                title: "b".into(),
                monitor: String::new(),
                minimized: false,
                attention: false,
                foreground: true,
            },
            crate::apps::WindowInfo {
                hwnd: 2,
                title: "a".into(),
                monitor: String::new(),
                minimized: true,
                attention: false,
                foreground: false,
            },
        ],
        foreground: true,
        attention: false,
        starting: false,
    };
    let w = window_refs(&info, Some(2));
    assert_eq!(w, vec![win(2, "a", true), win(3, "b", false)]);
    assert_eq!(
        window_refs(&info, Some(99)),
        vec![win(3, "b", false), win(2, "a", true)]
    );
    assert_eq!(window_refs(&info, None)[0].hwnd, 3);
}
