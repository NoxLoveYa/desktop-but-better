use super::open::window_refs;
use super::pick::{apply_edit, choose_settings_exe, settings_exe, Ctx, Edit, Outcome};
use super::*;
use crate::apps::{AppId, AppInfo};
use dbb_config::SettingsApp;
use std::path::{Path, PathBuf};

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
    let shell = Path::new(r"C:\dbb\dbb-shell.exe");
    assert_eq!(
        settings_exe(shell, SettingsApp::Classic),
        PathBuf::from(r"C:\dbb\dbb-settings.exe")
    );
    assert_eq!(
        settings_exe(shell, SettingsApp::Glass),
        PathBuf::from(r"C:\dbb\dbb-settings-glass.exe")
    );
    assert_eq!(Page::Dock.arg(), "dock");
}

#[test]
fn the_glass_exe_is_used_when_it_is_there_and_the_classic_one_when_it_is_missing() {
    let shell = Path::new(r"C:\dbb\dbb-shell.exe");
    let classic = PathBuf::from(r"C:\dbb\dbb-settings.exe");
    let glass = PathBuf::from(r"C:\dbb\dbb-settings-glass.exe");
    // Glass asked and present.
    assert_eq!(
        choose_settings_exe(shell, SettingsApp::Glass, |_| true),
        (glass.clone(), false)
    );
    // Glass asked and missing: classic, flagged for the log.
    assert_eq!(
        choose_settings_exe(shell, SettingsApp::Glass, |p| p == classic),
        (classic.clone(), true)
    );
    // Classic asked: never looks for the glass exe, never falls back.
    assert_eq!(
        choose_settings_exe(shell, SettingsApp::Classic, |p| p == glass),
        (classic, false)
    );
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
                opened: 1,
            },
            crate::apps::WindowInfo {
                hwnd: 2,
                title: "a".into(),
                monitor: String::new(),
                minimized: true,
                attention: false,
                foreground: false,
                opened: 0,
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
