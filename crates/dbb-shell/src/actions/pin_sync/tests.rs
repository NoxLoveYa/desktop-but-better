use super::*;

fn pin(aumid: Option<&str>, path: Option<&str>) -> Pin {
    Pin {
        aumid: aumid.map(Into::into),
        path: path.map(Into::into),
        ..Pin::default()
    }
}

fn app(n: &str) -> Pin {
    pin(None, Some(&format!(r"C:\apps\{n}.exe")))
}

fn names(pins: &[Pin]) -> Vec<String> {
    pins.iter()
        .map(|p| {
            p.path
                .clone()
                .or(p.aumid.clone())
                .unwrap()
                .rsplit('\\')
                .next()
                .unwrap()
                .trim_end_matches(".exe")
                .to_string()
        })
        .collect()
}

#[derive(Default)]
struct State {
    pinned: Vec<Pin>,
    synced: Vec<String>,
    unpinned: Vec<String>,
}

impl State {
    fn sync(&mut self, windows: &[Pin]) -> Sync {
        sync(
            &mut self.pinned,
            &mut self.synced,
            &mut self.unpinned,
            windows,
        )
    }

    fn names(&self) -> Vec<String> {
        names(&self.pinned)
    }
}

#[test]
fn keys_prefer_the_aumid_and_ignore_case_and_slashes() {
    assert_eq!(
        key_of(&pin(Some("Vendor.App!Main"), Some(r"C:\x.exe"))).as_deref(),
        Some("aumid:vendor.app!main")
    );
    assert_eq!(
        key_of(&pin(Some(" "), Some("C:/X/A.EXE"))).as_deref(),
        Some(r"path:c:\x\a.exe")
    );
    assert_eq!(key_of(&Pin::default()), None);
}

#[test]
fn the_first_sync_takes_windows_order_and_keeps_dock_only_pins_after_it() {
    let mut s = State {
        pinned: vec![app("c"), app("mine"), app("a")],
        ..State::default()
    };
    let r = s.sync(&[app("a"), app("b"), app("c")]);
    assert_eq!(s.names(), ["a", "b", "c", "mine"]);
    assert_eq!((r.added, r.removed, r.reordered), (1, 0, true));
    assert_eq!(s.synced.len(), 3);
    // The second start with nothing new changes nothing.
    let before = s.pinned.clone();
    assert_eq!(s.sync(&[app("a"), app("b"), app("c")]), Sync::default());
    assert_eq!(s.pinned, before);
}

#[test]
fn an_existing_dock_pin_keeps_its_own_fields() {
    let mine = Pin {
        name: Some("Mine".into()),
        args: Some("-x".into()),
        ..app("a")
    };
    let mut s = State {
        pinned: vec![mine.clone()],
        ..State::default()
    };
    s.sync(&[app("a")]);
    assert_eq!(s.pinned, [mine]);
}

#[test]
fn a_pin_made_in_windows_is_added_at_its_windows_position() {
    let mut s = State::default();
    s.sync(&[app("a"), app("c")]);
    let r = s.sync(&[app("a"), app("b"), app("c")]);
    assert_eq!(
        (s.names(), r.added),
        (["a", "b", "c"].map(String::from).to_vec(), 1)
    );
    // At the front and at the end too.
    s.sync(&[app("z"), app("a"), app("b"), app("c"), app("d")]);
    assert_eq!(s.names(), ["z", "a", "b", "c", "d"]);
}

#[test]
fn after_the_user_reorders_new_pins_go_to_the_end() {
    let mut s = State::default();
    s.sync(&[app("a"), app("b"), app("c")]);
    s.pinned.swap(0, 2); // the user dragged c to the front
    s.sync(&[app("a"), app("n"), app("b"), app("c")]);
    assert_eq!(s.names(), ["c", "b", "a", "n"]);
}

#[test]
fn a_pin_windows_dropped_goes_but_the_users_own_pins_stay() {
    let mut s = State::default();
    s.sync(&[app("a"), app("b")]);
    s.pinned.push(app("mine"));
    let r = s.sync(&[app("a")]);
    assert_eq!(
        (s.names(), r.removed),
        (["a", "mine"].map(String::from).to_vec(), 1)
    );
    assert_eq!(s.synced, [r"path:c:\apps\a.exe"]);
    // Windows has nothing pinned at all: only what was synced goes.
    let r = s.sync(&[]);
    assert_eq!((s.names(), r.removed), (vec!["mine".to_string()], 1));
    assert!(s.synced.is_empty());
}

#[test]
fn a_pin_the_user_removed_stays_removed_until_windows_pins_it_again() {
    let mut s = State::default();
    s.sync(&[app("a"), app("b")]);
    s.pinned.retain(|p| names(std::slice::from_ref(p)) != ["b"]);
    let r = s.sync(&[app("a"), app("b")]);
    assert_eq!((s.names(), r.added), (vec!["a".to_string()], 0));
    assert_eq!(s.unpinned, [r"path:c:\apps\b.exe"]);
    // Still removed on the start after that.
    s.sync(&[app("a"), app("b")]);
    assert_eq!(s.names(), ["a"]);
    // Windows unpins it: the memory goes with it. Pinned again there, it is new again.
    s.sync(&[app("a")]);
    assert!(s.unpinned.is_empty());
    let r = s.sync(&[app("a"), app("b")]);
    assert_eq!(
        (s.names(), r.added),
        (["a", "b"].map(String::from).to_vec(), 1)
    );
}

#[test]
fn a_pin_the_user_added_and_windows_pins_later_becomes_a_synced_pin() {
    let mut s = State {
        pinned: vec![app("a")],
        ..State::default()
    };
    s.sync(&[app("b")]);
    assert_eq!(s.names(), ["b", "a"]);
    s.sync(&[app("b"), app("a")]);
    assert_eq!(s.synced.len(), 2);
    // Unpinned in Windows now, it goes like the others.
    s.sync(&[app("b")]);
    assert_eq!(s.names(), ["b"]);
}

#[test]
fn an_app_known_by_aumid_and_by_path_is_one_pin() {
    let discord = pin(
        Some("com.squirrel.Discord.Discord"),
        Some(r"C:\d\Discord.exe"),
    );
    let mut s = State {
        pinned: vec![discord.clone()],
        ..State::default()
    };
    // Windows lists it by the AUMID only (a record without a file).
    let r = s.sync(&[pin(Some("com.squirrel.Discord.Discord"), None)]);
    assert_eq!((r.added, s.pinned.clone()), (0, vec![discord.clone()]));
    // Then the pin gains a path in Windows: same app, same key family, nothing removed.
    let r = s.sync(&[
        pin(None, Some(r"C:\d\Discord.exe")),
        pin(Some("com.squirrel.Discord.Discord"), None),
    ]);
    assert_eq!((r.added, r.removed, s.pinned.len()), (0, 0, 1));
}

#[test]
fn explorer_by_aumid_matches_a_pin_by_its_image() {
    let mut s = State {
        pinned: vec![pin(None, Some(r"C:\Windows\explorer.exe"))],
        ..State::default()
    };
    let r = s.sync(&[pin(Some("Microsoft.Windows.Explorer"), None)]);
    assert_eq!((r.added, s.pinned.len()), (0, 1));
}

#[test]
fn a_key_that_changed_form_does_not_remove_the_pin() {
    // The last sync knew the app by its path; now Windows lists it with the AUMID and the same path.
    let mut s = State {
        pinned: vec![app("a")],
        synced: vec![r"path:c:\apps\a.exe".into()],
        ..State::default()
    };
    let r = s.sync(&[pin(Some("A.App"), Some(r"C:\apps\a.exe"))]);
    assert_eq!((r.removed, r.added, s.pinned.len()), (0, 0, 1));
    assert_eq!(s.synced, ["aumid:a.app"]);
}

#[test]
fn repeats_and_pins_without_a_target_in_windows_list_are_ignored() {
    let mut s = State::default();
    let r = s.sync(&[app("a"), pin(None, Some(r"c:\APPS\A.exe")), Pin::default()]);
    assert_eq!((r.added, s.pinned.len(), s.synced.len()), (1, 1, 1));
}

#[test]
fn the_file_is_written_once_and_keeps_other_keys() {
    let dir = std::env::temp_dir().join(format!("dbb-pinsync-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("settings.json");
    dbb_config::atomic_write(&file, r#"{"future": 1, "dock": {"icon_px": 60}}"#).unwrap();

    assert_eq!(
        sync_file(&file, None).unwrap(),
        None,
        "unreadable taskbar: nothing changes"
    );
    assert_eq!(dbb_config::load(&file).unwrap().settings.dock.pinned, []);

    let r = sync_file(&file, Some(&[app("a"), app("b")]))
        .unwrap()
        .unwrap();
    assert_eq!((r.sync.added, r.before.len(), r.after.len()), (2, 0, 2));
    let s = dbb_config::load(&file).unwrap().settings;
    assert_eq!(
        (
            s.dock.pinned.len(),
            s.dock.windows_pins.len(),
            s.dock.pins_imported,
            s.dock.icon_px
        ),
        (2, 2, true, 60)
    );
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"future\": 1"));

    // The same taskbar again: the file does not change at all.
    let again = sync_file(&file, Some(&[app("a"), app("b")]))
        .unwrap()
        .unwrap();
    assert_eq!(again.sync, Sync::default());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    let _ = std::fs::remove_dir_all(&dir);
}
