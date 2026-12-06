use super::*;
use crate::preset::{capture, import_json};
use crate::Settings;
use std::sync::atomic::{AtomicU32, Ordering};

/// A fresh folder under the system temp dir, removed on drop. The presets folder is `dir()`, made by the first save.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "dbb-preset-folder-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        Self(dir)
    }

    fn dir(&self) -> PathBuf {
        self.0.join("presets")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

fn preset(name: &str, icon_px: u32) -> Preset {
    let mut s = Settings::default();
    s.dock.icon_px = icon_px;
    capture(&s, name)
}

fn shown(dir: &Path) -> Vec<String> {
    list(dir)
        .iter()
        .map(|l| l.display_name().to_string())
        .collect()
}

#[test]
fn a_missing_folder_is_an_empty_list() {
    let s = Scratch::new();
    assert!(list(&s.dir()).is_empty());
}

#[test]
fn save_list_rename_delete() {
    let s = Scratch::new();
    let dir = s.dir();
    let path = save(&dir, &preset("Evening", 70), false).unwrap();
    assert_eq!(path, dir.join("evening.json"));
    save(&dir, &preset("Day", 60), false).unwrap();
    assert_eq!(shown(&dir), ["Day", "Evening"]);

    let listed = list(&dir);
    let evening = listed
        .iter()
        .find(|l| l.display_name() == "Evening")
        .unwrap();
    assert_eq!(
        evening
            .item
            .as_ref()
            .unwrap()
            .preset
            .settings()
            .dock
            .icon_px,
        70
    );

    rename(&dir, &path, "Night", false).unwrap();
    assert_eq!(shown(&dir), ["Day", "Night"]);
    // The file name stays; the content moves on.
    assert!(path.exists());
    let again = import_json(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        (again.name.as_str(), again.preset.settings().dock.icon_px),
        ("Night", 70)
    );

    delete(&dir, &path).unwrap();
    assert_eq!(shown(&dir), ["Day"]);
    assert!(delete(&dir, &path).is_err());
}

#[test]
fn a_taken_slug_gets_a_number() {
    let s = Scratch::new();
    let dir = s.dir();
    // Different names, same slug.
    let a = save(&dir, &preset("My look!", 60), false).unwrap();
    let b = save(&dir, &preset("my  look?", 61), false).unwrap();
    let c = save(&dir, &preset("MY-LOOK", 62), false).unwrap();
    assert_eq!(
        names(&dir),
        ["my-look-2.json", "my-look-3.json", "my-look.json"]
    );
    assert_eq!(a.file_name().unwrap(), "my-look.json");
    assert_eq!(b.file_name().unwrap(), "my-look-2.json");
    assert_eq!(c.file_name().unwrap(), "my-look-3.json");
}

#[test]
fn a_taken_name_asks_before_it_replaces() {
    let s = Scratch::new();
    let dir = s.dir();
    let first = save(&dir, &preset("Evening", 60), false).unwrap();
    let Err(FolderError::NameTaken(taken)) = save(&dir, &preset("EVENING", 80), false) else {
        panic!("expected NameTaken")
    };
    assert_eq!(taken, first);
    assert_eq!(
        list(&dir)[0]
            .item
            .as_ref()
            .unwrap()
            .preset
            .settings()
            .dock
            .icon_px,
        60
    );
    let replaced = save(&dir, &preset("EVENING", 80), true).unwrap();
    assert_eq!(replaced, first);
    let listed = list(&dir);
    assert_eq!(listed.len(), 1);
    assert_eq!(
        listed[0]
            .item
            .as_ref()
            .unwrap()
            .preset
            .settings()
            .dock
            .icon_px,
        80
    );
}

#[test]
fn rename_to_a_taken_name_asks_and_replace_removes_the_other_file() {
    let s = Scratch::new();
    let dir = s.dir();
    let a = save(&dir, &preset("A", 60), false).unwrap();
    let b = save(&dir, &preset("B", 70), false).unwrap();
    assert!(matches!(
        rename(&dir, &a, "b", false),
        Err(FolderError::NameTaken(p)) if p == b
    ));
    assert_eq!(shown(&dir), ["A", "B"]);
    rename(&dir, &a, "b", true).unwrap();
    assert_eq!(shown(&dir), ["b"]);
    assert_eq!(names(&dir), ["a.json"]);
    // The same name in another case is a rename, not a clash.
    rename(&dir, &a, "B", false).unwrap();
    assert_eq!(shown(&dir), ["B"]);
}

#[test]
fn built_in_names_and_empty_names_are_refused() {
    let s = Scratch::new();
    let dir = s.dir();
    for name in ["Default", "clear glass", " Minimal "] {
        assert!(matches!(
            save(&dir, &preset(name, 60), true),
            Err(FolderError::Reserved)
        ));
    }
    let ok = save(&dir, &preset("Mine", 60), false).unwrap();
    assert!(matches!(
        rename(&dir, &ok, "default", true),
        Err(FolderError::Reserved)
    ));
    assert!(matches!(
        rename(&dir, &ok, " \u{202e} ", false),
        Err(FolderError::BadName)
    ));
    // Not even a hand-made preset value can carry an empty name in.
    let mut empty = preset("x", 60);
    empty.name = String::new();
    assert!(matches!(
        save(&dir, &empty, false),
        Err(FolderError::BadName)
    ));
}

#[test]
fn files_that_are_not_presets_are_listed_as_errors() {
    let s = Scratch::new();
    let dir = s.dir();
    save(&dir, &preset("Good", 60), false).unwrap();
    std::fs::write(dir.join("big.json"), "x".repeat(17 * 1024)).unwrap();
    std::fs::write(dir.join("broken.json"), "not json at all").unwrap();
    std::fs::write(dir.join("binary.json"), [0xff, 0xfe, 0x00]).unwrap();
    std::fs::write(
        dir.join("newer.json"),
        r#"{"dbb_preset":2,"name":"N","settings":{}}"#,
    )
    .unwrap();
    std::fs::write(dir.join("notes.txt"), "ignored").unwrap();
    std::fs::create_dir(dir.join("dir.json")).unwrap();

    let listed = list(&dir);
    let by = |file: &str| listed.iter().find(|l| l.file_name == file).unwrap();
    assert_eq!(listed.len(), 5);
    assert_eq!(by("big.json").item, Err(ImportError::TooLarge));
    assert!(matches!(
        by("broken.json").item,
        Err(ImportError::NotPreset(_))
    ));
    assert!(matches!(
        by("binary.json").item,
        Err(ImportError::NotPreset(_))
    ));
    assert_eq!(by("newer.json").item, Err(ImportError::NewerVersion));
    assert!(by("good.json").item.is_ok());
    assert_eq!(by("broken.json").display_name(), "broken.json");

    // A broken file can be deleted but not renamed, and does not block its name.
    let broken = dir.join("broken.json");
    assert!(matches!(
        rename(&dir, &broken, "X", false),
        Err(FolderError::Invalid(_))
    ));
    delete(&dir, &broken).unwrap();
    assert!(!broken.exists());
}

#[test]
fn the_list_is_sorted_by_name_ignoring_case() {
    let s = Scratch::new();
    let dir = s.dir();
    for name in ["beta", "Alpha", "gamma", "Delta"] {
        save(&dir, &preset(name, 60), false).unwrap();
    }
    assert_eq!(shown(&dir), ["Alpha", "beta", "Delta", "gamma"]);
}

#[test]
fn at_most_two_hundred_files_are_read() {
    let s = Scratch::new();
    let dir = s.dir();
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..=MAX_FILES + 4 {
        std::fs::write(dir.join(format!("f{i:03}.json")), "x").unwrap();
    }
    assert_eq!(list(&dir).len(), MAX_FILES);
}

#[test]
fn delete_and_rename_stay_inside_the_folder() {
    let s = Scratch::new();
    let dir = s.dir();
    save(&dir, &preset("Keep", 60), false).unwrap();
    let outside = s.0.join("outside.json");
    std::fs::write(&outside, "{}").unwrap();
    assert!(matches!(
        delete(&dir, &outside),
        Err(FolderError::NotInFolder)
    ));
    assert!(matches!(
        delete(&dir, &dir.join("..").join("outside.json")),
        Err(FolderError::NotInFolder)
    ));
    assert!(matches!(
        delete(&dir, &dir.join("keep.txt")),
        Err(FolderError::NotInFolder)
    ));
    assert!(matches!(
        rename(&dir, &outside, "x", false),
        Err(FolderError::NotInFolder)
    ));
    assert!(outside.exists());
}

#[test]
fn no_temp_files_are_left() {
    let s = Scratch::new();
    let dir = s.dir();
    let a = save(&dir, &preset("One", 60), false).unwrap();
    save(&dir, &preset("Two", 61), false).unwrap();
    save(&dir, &preset("One", 62), true).unwrap();
    rename(&dir, &a, "Uno", false).unwrap();
    assert!(
        names(&dir).iter().all(|n| n.ends_with(".json")),
        "{:?}",
        names(&dir)
    );
    assert_eq!(names(&dir).len(), 2);
}

#[test]
fn slugs() {
    assert_eq!(slug("Clear Glass"), "clear-glass");
    assert_eq!(slug("  --Evening, v2!  "), "evening-v2");
    assert_eq!(slug("Été"), "t");
    assert_eq!(slug("日本語"), "preset");
    assert_eq!(slug(""), "preset");
    assert_eq!(slug("a/b\\c:d"), "a-b-c-d");
    let long = slug(&"abc def ".repeat(20));
    assert!(long.len() <= 48 && !long.ends_with('-') && !long.starts_with('-'));
    assert_eq!(slug(&format!("{}-x", "a".repeat(47))), "a".repeat(47));
    for dev in ["con", "NUL", "Com1", "lpt9", "aux", "PRN"] {
        assert_eq!(slug(dev), format!("{}-preset", dev.to_lowercase()), "{dev}");
    }
    assert_eq!(slug("com0"), "com0");
    assert_eq!(slug("console"), "console");
}

#[test]
fn a_preset_called_con_is_saved_under_a_safe_file_name() {
    let s = Scratch::new();
    let dir = s.dir();
    let path = save(&dir, &preset("CON", 60), false).unwrap();
    assert_eq!(path.file_name().unwrap(), "con-preset.json");
    assert_eq!(shown(&dir), ["CON"]);
}
