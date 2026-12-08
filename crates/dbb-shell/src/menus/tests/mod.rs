mod app_menus;
mod dock_empty;

use super::pick::{Ctx, Outcome};
use super::*;
use crate::actions::WindowRef;
use crate::popover;
use crate::popup::Anchor;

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
        Cmd::WindowsSettings,
        Cmd::TaskManager,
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
            "Windows Settings",
            "Task Manager",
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
            "Windows Settings",
            "Task Manager",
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
    assert_eq!(pick("Windows Settings"), Outcome::WindowsSettings);
    assert_eq!(pick("Task Manager"), Outcome::TaskManager);
    // About, Restart, Quit and the Windows launchers mean nothing in another menu.
    assert_eq!(resolve(Cmd::Quit.id(), &Ctx::DockEmpty, &s), Outcome::None);
    assert_eq!(resolve(Cmd::About.id(), &Ctx::DockEmpty, &s), Outcome::None);
    for cmd in [Cmd::WindowsSettings, Cmd::TaskManager] {
        assert_eq!(resolve(cmd.id(), &Ctx::DockEmpty, &s), Outcome::None);
    }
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
