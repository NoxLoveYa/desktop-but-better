use super::*;
use crate::launcher::testutil::TempDir;

fn pin(aumid: Option<&str>, path: Option<&str>, name: &str) -> Pin {
    Pin {
        aumid: aumid.map(Into::into),
        path: path.map(Into::into),
        args: None,
        name: Some(name.into()),
    }
}

fn classic(path: &str, name: &str) -> Pin {
    pin(None, Some(path), name)
}

fn settings_of(dock: &[Pin], own: Option<&[Pin]>) -> Settings {
    let mut s = Settings::default();
    s.dock.pinned = dock.to_vec();
    s.launcher.pinned = own.map(<[Pin]>::to_vec);
    s
}

/// The settings file with `s` written to it, and the pins applied from it.
fn on_disk(dir: &TempDir, s: &Settings) -> (PathBuf, Pins) {
    let file = dir.path("settings.json");
    dbb_config::update(&file, |w| *w = s.clone()).unwrap();
    let mut pins = Pins::new(Some(file.clone()));
    pins.apply(&dbb_config::load(&file).unwrap().settings);
    (file, pins)
}

fn read(file: &std::path::Path) -> Settings {
    dbb_config::load(file).unwrap().settings
}

fn keys(pins: &Pins) -> Vec<String> {
    pins.tiles().into_iter().map(|t| t.key).collect()
}

fn a() -> Pin {
    classic(r"C:\apps\a.exe", "A")
}

fn b() -> Pin {
    classic(r"C:\apps\b.exe", "B")
}

fn c() -> Pin {
    pin(Some("Contoso.C_abc!App"), None, "C")
}

#[test]
fn while_the_list_is_absent_the_tiles_are_the_docks_copy() {
    let dir = TempDir::new("pins-absent");
    let (file, pins) = on_disk(&dir, &settings_of(&[a(), b()], None));
    assert_eq!(keys(&pins), [r"app:C:\apps\a.exe", r"app:C:\apps\b.exe"]);
    assert_eq!(read(&file).launcher.pinned, None);
}

#[test]
fn the_first_open_writes_the_copy_once_and_the_lists_then_stay_apart() {
    let dir = TempDir::new("pins-seed");
    let (file, mut pins) = on_disk(&dir, &settings_of(&[a(), b()], None));
    pins.seed();
    assert_eq!(read(&file).launcher.pinned, Some(vec![a(), b()]));
    assert!(!pins.absent);
    // The dock changes afterwards: the launcher's list does not follow, and a second open writes nothing.
    dbb_config::update(&file, |s| s.dock.pinned = vec![c()]).unwrap();
    pins.apply(&read(&file));
    pins.seed();
    assert_eq!(read(&file).launcher.pinned, Some(vec![a(), b()]));
    assert_eq!(keys(&pins), [r"app:C:\apps\a.exe", r"app:C:\apps\b.exe"]);
    assert_eq!(read(&file).dock.pinned, vec![c()]);
}

#[test]
fn an_empty_list_is_the_users_and_is_never_seeded() {
    let dir = TempDir::new("pins-empty");
    let (file, mut pins) = on_disk(&dir, &settings_of(&[a(), b()], Some(&[])));
    assert!(pins.tiles().is_empty());
    pins.seed();
    assert_eq!(read(&file).launcher.pinned, Some(Vec::new()));
    assert!(pins.tiles().is_empty());
}

#[test]
fn a_stale_copy_in_memory_never_writes_a_second_seed() {
    let dir = TempDir::new("pins-stale");
    let (file, mut pins) = on_disk(&dir, &settings_of(&[a(), b()], None));
    // Someone else (the settings window, another run) wrote the list after this copy was read.
    dbb_config::update(&file, |s| s.launcher.pinned = Some(vec![c()])).unwrap();
    assert!(pins.absent);
    pins.seed();
    assert_eq!(read(&file).launcher.pinned, Some(vec![c()]));
    assert_eq!(keys(&pins), ["app:Contoso.C_abc!App"]);
}

#[test]
fn without_a_settings_file_the_seed_changes_nothing_in_memory() {
    let mut pins = Pins::new(None);
    pins.apply(&settings_of(&[a()], None));
    pins.seed();
    assert_eq!(keys(&pins), [r"app:C:\apps\a.exe"]);
    assert!(pins.absent);
}

#[test]
fn a_tile_has_the_apps_folder_launch_for_an_aumid_and_the_path_otherwise() {
    let packaged = tile_of(&c()).unwrap();
    assert_eq!(packaged.key, "app:Contoso.C_abc!App");
    assert_eq!(
        packaged.launch,
        Target::AppsFolder("Contoso.C_abc!App".into())
    );
    assert_eq!(packaged.admin_path, None);
    let both = tile_of(&pin(Some("Chrome"), Some(r"C:\x\chrome.exe"), "Chrome")).unwrap();
    assert_eq!(both.key, "app:Chrome");
    assert_eq!(both.launch, Target::AppsFolder("Chrome".into()));
    assert_eq!(both.admin_path.as_deref(), Some(r"C:\x\chrome.exe"));
    let plain = tile_of(&a()).unwrap();
    assert_eq!(plain.launch, Target::Path(r"C:\apps\a.exe".into()));
    assert_eq!(plain.name, "A");
    assert_eq!(tile_of(&Pin::default()), None);
}

#[test]
fn a_nameless_pin_is_named_by_its_file() {
    let nameless = Pin {
        name: None,
        ..classic(r"C:\apps\tool.exe", "")
    };
    assert_eq!(tile_of(&nameless).unwrap().name, "tool");
}

#[test]
fn a_pin_with_arguments_starts_by_its_path_with_them() {
    let with_args = Pin {
        args: Some("--profile 2".into()),
        ..pin(Some("Chrome"), Some(r"C:\x\chrome.exe"), "Chrome")
    };
    let dir = TempDir::new("pins-args");
    let (_, pins) = on_disk(&dir, &settings_of(&[], Some(&[with_args, a()])));
    let tile = &pins.tiles()[0];
    assert_eq!(tile.launch, Target::Path(r"C:\x\chrome.exe".into()));
    let target = pins.target_for("app:Chrome").unwrap();
    assert_eq!(target.path.as_deref(), Some(r"C:\x\chrome.exe"));
    assert_eq!(target.args.as_deref(), Some("--profile 2"));
    assert_eq!(pins.target_for(r"app:C:\apps\a.exe"), None);
    assert_eq!(pins.target_for("app:nothing"), None);
}

#[test]
fn pinning_and_unpinning_in_the_launcher_list() {
    let dir = TempDir::new("pins-set");
    let (file, mut pins) = on_disk(&dir, &settings_of(&[], Some(&[a()])));
    let tile_b = tile_of(&b()).unwrap();
    pins.set_pin(PinList::Launcher, &tile_b, true);
    pins.set_pin(PinList::Launcher, &tile_b, true);
    assert_eq!(read(&file).launcher.pinned, Some(vec![a(), b()]));
    pins.set_pin(PinList::Launcher, &tile_of(&a()).unwrap(), false);
    assert_eq!(read(&file).launcher.pinned, Some(vec![b()]));
    assert_eq!(keys(&pins), [r"app:C:\apps\b.exe"]);
    assert!(read(&file).dock.pinned.is_empty());
}

#[test]
fn pin_to_dock_writes_the_docks_list_and_leaves_the_launchers_alone() {
    let dir = TempDir::new("pins-dock");
    let (file, mut pins) = on_disk(&dir, &settings_of(&[a()], Some(&[b()])));
    pins.set_pin(PinList::Dock, &tile_of(&c()).unwrap(), true);
    assert_eq!(read(&file).dock.pinned, vec![a(), c()]);
    assert_eq!(read(&file).launcher.pinned, Some(vec![b()]));
    pins.set_pin(PinList::Dock, &tile_of(&a()).unwrap(), false);
    assert_eq!(read(&file).dock.pinned, vec![c()]);
    assert_eq!(keys(&pins), [r"app:C:\apps\b.exe"]);
}

#[test]
fn a_tile_pinned_again_keeps_the_arguments_of_the_launchers_pin() {
    let with_args = Pin {
        args: Some("-x".into()),
        ..classic(r"C:\apps\tool.exe", "Tool")
    };
    let dir = TempDir::new("pins-keep-args");
    let (file, mut pins) = on_disk(
        &dir,
        &settings_of(&[], Some(std::slice::from_ref(&with_args))),
    );
    pins.set_pin(PinList::Dock, &tile_of(&with_args).unwrap(), true);
    assert_eq!(read(&file).dock.pinned, vec![with_args]);
}

#[test]
fn a_tile_made_from_a_search_result_becomes_a_pin_like_the_docks() {
    let packaged = Tile {
        key: "app:Contoso.C_abc!App".into(),
        name: "C".into(),
        launch: Target::AppsFolder("Contoso.C_abc!App".into()),
        admin_path: Some(r"C:\ignored.exe".into()),
    };
    assert_eq!(
        pin_of(&packaged, &[]),
        Some(pin(Some("Contoso.C_abc!App"), None, "C"))
    );
    let classic_app = Tile {
        key: r"app:{GUID}\a\a.exe".into(),
        name: "A".into(),
        launch: Target::AppsFolder(r"{GUID}\a\a.exe".into()),
        admin_path: Some(r"C:\apps\a.exe".into()),
    };
    assert_eq!(
        pin_of(&classic_app, &[]),
        Some(pin(Some(r"{GUID}\a\a.exe"), Some(r"C:\apps\a.exe"), "A"))
    );
}

#[test]
fn a_tile_that_opens_a_uri_cannot_be_pinned() {
    let dir = TempDir::new("pins-uri");
    let (file, mut pins) = on_disk(&dir, &settings_of(&[], Some(&[a()])));
    let settings_page = Tile {
        key: "set:ms-settings:display".into(),
        name: "Display".into(),
        launch: Target::Uri("ms-settings:display".into()),
        admin_path: None,
    };
    pins.set_pin(PinList::Launcher, &settings_page, true);
    assert_eq!(read(&file).launcher.pinned, Some(vec![a()]));
}

#[test]
fn reordering_moves_a_pin_and_ignores_impossible_moves() {
    let dir = TempDir::new("pins-move");
    let (file, mut pins) = on_disk(&dir, &settings_of(&[], Some(&[a(), b(), c()])));
    pins.move_pin(0, 2);
    assert_eq!(read(&file).launcher.pinned, Some(vec![b(), c(), a()]));
    pins.move_pin(2, 0);
    assert_eq!(read(&file).launcher.pinned, Some(vec![a(), b(), c()]));
    pins.move_pin(1, 99);
    assert_eq!(read(&file).launcher.pinned, Some(vec![a(), c(), b()]));
    pins.move_pin(7, 0);
    pins.move_pin(1, 1);
    assert_eq!(read(&file).launcher.pinned, Some(vec![a(), c(), b()]));
    assert_eq!(
        keys(&pins),
        [
            r"app:C:\apps\a.exe",
            "app:Contoso.C_abc!App",
            r"app:C:\apps\b.exe"
        ]
    );
}

const PROXY: &str = r"C:\Program Files\Edge\msedge_proxy.exe";

fn pwa(aumid: &str, name: &str) -> Pin {
    pin(Some(aumid), Some(PROXY), name)
}

#[test]
fn two_web_apps_sharing_one_executable_are_two_pins_in_both_lists() {
    let (mail, chat) = (pwa("Edge.PWA.Mail", "Mail"), pwa("Edge.PWA.Chat", "Chat"));
    let dir = TempDir::new("pins-pwa");
    let (file, mut pins) = on_disk(&dir, &settings_of(&[], Some(&[])));
    for list in [PinList::Launcher, PinList::Dock] {
        pins.set_pin(list, &tile_of(&mail).unwrap(), true);
        pins.set_pin(list, &tile_of(&chat).unwrap(), true);
    }
    assert_eq!(
        read(&file).launcher.pinned,
        Some(vec![mail.clone(), chat.clone()])
    );
    assert_eq!(read(&file).dock.pinned, vec![mail.clone(), chat.clone()]);
    for list in [PinList::Launcher, PinList::Dock] {
        pins.set_pin(list, &tile_of(&mail).unwrap(), false);
    }
    assert_eq!(read(&file).launcher.pinned, Some(vec![chat.clone()]));
    assert_eq!(read(&file).dock.pinned, vec![chat]);
}

#[test]
fn a_pin_without_an_aumid_is_still_matched_by_its_path() {
    assert!(same_app(
        &pwa("Edge.PWA.Mail", "1"),
        &classic(&PROXY.to_uppercase(), "2")
    ));
    assert!(!same_app(
        &pwa("Edge.PWA.Mail", "1"),
        &pwa("Edge.PWA.Chat", "2")
    ));
}

#[test]
fn only_an_app_tile_can_be_pinned() {
    let dir = TempDir::new("pins-kinds");
    let (file, mut pins) = on_disk(&dir, &settings_of(&[], Some(&[a()])));
    for (key, launch) in [
        (
            "cpl:::{A}".to_owned(),
            Target::Path("::{26EE0668-A00A-44D7-9371-BEB064C98683}".into()),
        ),
        (
            r"file:C:\Work\plan.docx".to_owned(),
            Target::Path(r"C:\Work\plan.docx".into()),
        ),
        (
            "place:downloads".to_owned(),
            Target::Path(r"C:\Users\Ada\Downloads".into()),
        ),
        ("act:lock".to_owned(), Target::Path(String::new())),
        (
            "set:x".to_owned(),
            Target::AppsFolder("Contoso.C_abc!App".into()),
        ),
    ] {
        let tile = Tile {
            key,
            name: "T".into(),
            launch,
            admin_path: None,
        };
        for list in [PinList::Launcher, PinList::Dock] {
            pins.set_pin(list, &tile, true);
        }
    }
    assert_eq!(read(&file).launcher.pinned, Some(vec![a()]));
    assert!(read(&file).dock.pinned.is_empty());
}

#[test]
fn a_pin_with_an_aumid_and_arguments_starts_by_its_path_without_the_aumid() {
    let with_args = Pin {
        args: Some("--app=https://x".into()),
        ..pwa("Edge.PWA.Mail", "Mail")
    };
    let aumid_only = Pin {
        args: Some("-x".into()),
        ..pin(Some("Contoso.C_abc!App"), None, "C")
    };
    let dir = TempDir::new("pins-aumid-args");
    let (_, pins) = on_disk(&dir, &settings_of(&[], Some(&[with_args, aumid_only, c()])));
    let target = pins.target_for("app:Edge.PWA.Mail").unwrap();
    assert_eq!(target.aumid, None);
    assert_eq!(target.path.as_deref(), Some(PROXY));
    assert_eq!(target.args.as_deref(), Some("--app=https://x"));
    // No path to start it by: the pin as it is (the shell drops the arguments of an AUMID start).
    let packaged = pins.target_for("app:Contoso.C_abc!App").unwrap();
    assert_eq!(packaged.aumid.as_deref(), Some("Contoso.C_abc!App"));
}

#[test]
fn a_place_is_a_tile_place_even_when_a_pin_has_no_tile() {
    let dir = TempDir::new("pins-move-invalid");
    // The file reader drops a pin with neither an AUMID nor a path, but not one whose values are only blanks.
    let broken = pin(Some("  "), Some(" "), "Broken");
    let list = [a(), broken.clone(), b(), c()];
    let (file, mut pins) = on_disk(&dir, &settings_of(&[], Some(&list)));
    assert_eq!(read(&file).launcher.pinned.unwrap().len(), 4);
    assert_eq!(pins.tiles().len(), 3);
    // Tiles are a, b, c: place 1 is b, place 2 is c.
    pins.move_pin(1, 2);
    assert_eq!(
        read(&file).launcher.pinned,
        Some(vec![a(), broken.clone(), c(), b()])
    );
    pins.move_pin(2, 0);
    assert_eq!(
        read(&file).launcher.pinned,
        Some(vec![b(), a(), broken, c()])
    );
    assert_eq!(
        keys(&pins),
        [
            r"app:C:\apps\b.exe",
            r"app:C:\apps\a.exe",
            "app:Contoso.C_abc!App"
        ]
    );
    pins.move_pin(3, 0);
    pins.move_pin(0, 9);
    assert_eq!(keys(&pins).len(), 3);
}

#[test]
fn the_same_app_is_found_by_aumid_or_by_path_ignoring_case() {
    assert!(same_app(
        &pin(Some("X!A"), None, "1"),
        &pin(Some("x!a"), Some(r"C:\o.exe"), "2")
    ));
    assert!(same_app(
        &classic(r"C:\Apps\A.exe", "1"),
        &classic("C:/apps/a.EXE", "2")
    ));
    assert!(!same_app(&a(), &b()));
    assert!(!same_app(&Pin::default(), &Pin::default()));
}
