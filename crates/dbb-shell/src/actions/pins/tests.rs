use super::super::lnk::tests::LinkBuilder;
use super::*;

fn env(name: &str) -> Option<String> {
    (name == "WINDIR").then(|| r"C:\Windows".to_string())
}

fn app(aumid: Option<&str>, path: Option<&str>) -> AppRef {
    AppRef {
        aumid: aumid.map(Into::into),
        image_path: path.map(Into::into),
        name: Some("App".into()),
        windows: Vec::new(),
    }
}

/// A scratch folder under the system temp dir, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("dbb-pins-test-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_links(dir: &Path) {
    // Written out of order on purpose; one packaged app, one classic app, one link with only a shell item.
    std::fs::write(
        dir.join("zeta.LNK"),
        LinkBuilder {
            id_list: true,
            local_path: Some(r"C:\z\zeta.exe"),
            unicode_info: true,
            args: Some("-x"),
            ..Default::default()
        }
        .build(),
    )
    .unwrap();
    std::fs::write(
        dir.join("Alpha.lnk"),
        LinkBuilder {
            id_list: true,
            aumid: Some("Pkg_8we!App"),
            ..Default::default()
        }
        .build(),
    )
    .unwrap();
    std::fs::write(
        dir.join("File Explorer.lnk"),
        LinkBuilder {
            id_list: true,
            ..Default::default()
        }
        .build(),
    )
    .unwrap();
    std::fs::write(dir.join("desktop.ini"), "[.ShellClassInfo]").unwrap();
    std::fs::write(dir.join("broken.lnk"), b"garbage").unwrap();
}

#[test]
fn link_with_aumid_and_target_keeps_both() {
    let link = ParsedLink {
        target: Some(r"%WINDIR%\a.exe".into()),
        args: Some("-p".into()),
        name: None,
        aumid: Some("Disc.Ord".into()),
        ..Default::default()
    };
    let pin = pin_from_link(Path::new(r"C:\x\Discord.lnk"), &link, &env);
    assert_eq!(
        pin,
        Pin {
            aumid: Some("Disc.Ord".into()),
            path: Some(r"C:\Windows\a.exe".into()),
            args: Some("-p".into()),
            name: Some("Discord".into())
        }
    );
}

#[test]
fn packaged_link_is_pinned_by_aumid_only() {
    let link = ParsedLink {
        target: Some(r"C:\Program Files\WindowsApps\p\a.exe".into()),
        args: Some("x".into()),
        name: None,
        aumid: Some("Pkg!App".into()),
        ..Default::default()
    };
    let pin = pin_from_link(Path::new("Terminal.lnk"), &link, &env);
    assert_eq!(
        (pin.aumid.as_deref(), pin.path, pin.args),
        (Some("Pkg!App"), None, None)
    );
}

#[test]
fn link_without_identity_is_pinned_by_the_link_path() {
    let pin = pin_from_link(
        Path::new(r"C:\t\File Explorer.lnk"),
        &ParsedLink::default(),
        &env,
    );
    assert_eq!(pin.path.as_deref(), Some(r"C:\t\File Explorer.lnk"));
    assert_eq!(pin.name.as_deref(), Some("File Explorer"));
}

#[test]
fn app_pins_follow_the_launch_rules() {
    let p = pin_from_app(&app(
        Some("Pkg!App"),
        Some(r"C:\Program Files\WindowsApps\a.exe"),
    ))
    .unwrap();
    assert_eq!((p.aumid.as_deref(), p.path), (Some("Pkg!App"), None));
    let p = pin_from_app(&app(Some("Disc.Ord"), Some(r"C:\d\d.exe"))).unwrap();
    assert_eq!(
        (p.aumid.as_deref(), p.path.as_deref()),
        (Some("Disc.Ord"), Some(r"C:\d\d.exe"))
    );
    assert!(pin_from_app(&app(None, None)).is_none());
}

#[test]
fn same_app_matches_by_aumid_or_path_ignoring_case() {
    let a = Pin {
        aumid: Some("X.Y".into()),
        path: Some(r"C:\a\b.exe".into()),
        ..Pin::default()
    };
    assert!(same_app(
        &a,
        &Pin {
            aumid: Some("x.y".into()),
            ..Pin::default()
        }
    ));
    assert!(same_app(
        &a,
        &Pin {
            path: Some("c:/A/B.EXE".into()),
            ..Pin::default()
        }
    ));
    assert!(!same_app(
        &a,
        &Pin {
            aumid: Some("other".into()),
            path: Some(r"C:\c.exe".into()),
            ..Pin::default()
        }
    ));
    assert!(!same_app(&Pin::default(), &Pin::default()));
}

#[test]
fn add_remove_and_find() {
    let mut pins = Vec::new();
    let a = app(None, Some(r"C:\a.exe"));
    assert!(find_pin(&pins, &a).is_none());
    assert!(add_pin(&mut pins, pin_from_app(&a).unwrap()));
    assert!(!add_pin(
        &mut pins,
        pin_from_app(&app(None, Some(r"c:\A.EXE"))).unwrap()
    ));
    assert_eq!(pins.len(), 1);
    assert!(find_pin(&pins, &a).is_some());
    assert_eq!(remove_pin(&mut pins, &pin_from_app(&a).unwrap()), 1);
    assert!(pins.is_empty());
}

#[test]
fn folder_is_read_in_name_order_and_bad_files_are_skipped() {
    let s = Scratch::new("read");
    write_links(&s.0);
    let pins = read_taskbar_pins(&s.0, &env).unwrap();
    let names: Vec<_> = pins.iter().map(|p| p.name.clone().unwrap()).collect();
    assert_eq!(names, ["Alpha", "File Explorer", "zeta"]);
    assert_eq!(pins[0].aumid.as_deref(), Some("Pkg_8we!App"));
    assert_eq!(
        (pins[2].path.as_deref(), pins[2].args.as_deref()),
        (Some(r"C:\z\zeta.exe"), Some("-x"))
    );
    assert!(read_taskbar_pins(&s.0.join("missing"), &env)
        .unwrap()
        .is_empty());
}

#[test]
fn a_folder_that_is_no_folder_is_an_error_and_a_missing_one_is_empty() {
    let s = Scratch::new("nofolder");
    let not_a_dir = s.0.join("file");
    std::fs::write(&not_a_dir, "x").unwrap();
    assert!(read_taskbar_pins(&not_a_dir, &env).is_err());
    assert!(read_taskbar_pins(&s.0.join("missing"), &env)
        .unwrap()
        .is_empty());
}

#[test]
fn pin_and_unpin_write_dock_pinned() {
    let s = Scratch::new("pin");
    let settings = s.0.join("settings.json");
    let a = app(Some("Disc.Ord"), Some(r"C:\d\d.exe"));
    pin_app(&settings, &a).unwrap();
    pin_app(&settings, &a).unwrap();
    assert_eq!(
        dbb_config::load(&settings)
            .unwrap()
            .settings
            .dock
            .pinned
            .len(),
        1
    );
    // The window reports another path casing and no AUMID: still the same app.
    unpin_app(&settings, &app(None, Some(r"c:\D\D.exe"))).unwrap();
    assert!(dbb_config::load(&settings)
        .unwrap()
        .settings
        .dock
        .pinned
        .is_empty());
}

#[test]
fn reorder_writes_the_new_order_and_refuses_a_changed_file() {
    let s = Scratch::new("reorder");
    let settings = s.0.join("settings.json");
    for p in ["a", "b", "c"] {
        dbb_config::update(&settings, |c| {
            c.dock.pinned.push(Pin {
                path: Some(format!(r"C:\{p}.exe")),
                ..Pin::default()
            })
        })
        .unwrap();
    }
    let keys: Vec<String> =
        crate::dock::items::pin_slots(&dbb_config::load(&settings).unwrap().settings.dock.pinned)
            .into_iter()
            .map(|(_, k)| k)
            .collect();
    let order = |pins: &[Pin]| {
        pins.iter()
            .map(|p| p.path.clone().unwrap())
            .collect::<Vec<_>>()
    };

    let saved = reorder_app(&settings, &keys, 0, 2).unwrap().expect("moved");
    assert_eq!(order(&saved), [r"C:\b.exe", r"C:\c.exe", r"C:\a.exe"]);
    assert_eq!(
        order(&dbb_config::load(&settings).unwrap().settings.dock.pinned),
        order(&saved),
        "on disk too"
    );

    // The dock still thinks the old order: the file changed under the drag, so nothing moves.
    assert_eq!(reorder_app(&settings, &keys, 0, 1).unwrap(), None);
    assert_eq!(
        order(&dbb_config::load(&settings).unwrap().settings.dock.pinned),
        order(&saved)
    );
}

/// Dry run on this PC: lists what the import would take from the real folder; writes nothing.
/// `cargo test -p dbb-shell dry_run -- --ignored --nocapture`
#[test]
#[ignore = "reads the owner's TaskBar folder"]
fn dry_run_on_this_pc() {
    let dir = taskbar_dir().unwrap();
    let pins = read_taskbar_pins(&dir, &process_env).unwrap();
    println!("{}: {} pins would be imported", dir.display(), pins.len());
    for p in &pins {
        println!("  {p:?}");
    }
}
