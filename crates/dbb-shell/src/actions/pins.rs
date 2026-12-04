//! Pins: building `dock.pinned` entries (from a running app, from a taskbar link), the pure list edits, and the
//! one-time import of the Windows taskbar pins (`docs/shell-design.md` 9, W6b).

use std::io;
use std::path::{Path, PathBuf};

use dbb_config::{Pin, Settings};

use super::lnk::{self, ParsedLink};
use super::AppRef;

/// A packaged (UWP/MSIX) AUMID is `<package family>!<app id>`; such an app starts only through its AUMID, never by
/// its image path under `WindowsApps`.
fn is_packaged(aumid: &str) -> bool {
    aumid.contains('!')
}

/// The pin for a running app. `None` when the app has neither an AUMID nor an image path to start it with.
pub fn pin_from_app(app: &AppRef) -> Option<Pin> {
    let aumid = app.aumid.clone().filter(|a| !a.is_empty());
    let path = match &aumid {
        Some(a) if is_packaged(a) => None,
        _ => app.image_path.clone().filter(|p| !p.is_empty()),
    };
    if aumid.is_none() && path.is_none() {
        return None;
    }
    Some(Pin { aumid, path, args: None, name: app.name.clone().filter(|n| !n.is_empty()) })
}

/// The pin for one `.lnk` of the taskbar folder. `file` is the link itself; its stem is the pin's name. The AUMID of
/// the link's property store wins as identity; the target stays as the way to start a classic app. A link with
/// neither (File Explorer: its target is a shell item) is pinned by the link's own path, which `ShellExecute` starts
/// like a double click.
pub fn pin_from_link(file: &Path, link: &ParsedLink, env: &dyn Fn(&str) -> Option<String>) -> Pin {
    let aumid = link.aumid.clone().filter(|a| !a.is_empty());
    let target = link.target.as_deref().map(|t| lnk::expand_env(t, env));
    let mut pin = Pin {
        aumid,
        path: target,
        args: link.args.clone(),
        name: file.file_stem().map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.is_empty()),
    };
    if pin.aumid.as_deref().is_some_and(is_packaged) {
        pin.path = None;
        pin.args = None;
    }
    if pin.aumid.is_none() && pin.path.is_none() {
        pin.path = Some(file.to_string_lossy().into_owned());
        pin.args = None;
    }
    pin
}

fn same_ignore_case(a: &str, b: &str) -> bool {
    a.replace('/', "\\").eq_ignore_ascii_case(&b.replace('/', "\\"))
}

/// Two pins are the same app when their AUMIDs are equal or their paths are (case-insensitive, as Windows paths are).
pub fn same_app(a: &Pin, b: &Pin) -> bool {
    let aumid = matches!((&a.aumid, &b.aumid), (Some(x), Some(y)) if x.eq_ignore_ascii_case(y));
    let path = matches!((&a.path, &b.path), (Some(x), Some(y)) if same_ignore_case(x, y));
    aumid || path
}

/// The pin of `pins` that belongs to the running app, if any (the dock menu shows "Unpin" for it, else "Pin").
pub fn find_pin<'a>(pins: &'a [Pin], app: &AppRef) -> Option<&'a Pin> {
    let me = pin_from_app(app)?;
    pins.iter().find(|p| same_app(p, &me))
}

/// Appends `pin` unless the same app is already there. Returns whether it was added.
pub fn add_pin(pins: &mut Vec<Pin>, pin: Pin) -> bool {
    if pins.iter().any(|p| same_app(p, &pin)) {
        return false;
    }
    pins.push(pin);
    true
}

/// Removes every pin of the same app as `pin`. Returns how many went.
pub fn remove_pin(pins: &mut Vec<Pin>, pin: &Pin) -> usize {
    let before = pins.len();
    pins.retain(|p| !same_app(p, pin));
    before - pins.len()
}

/// `existing` followed by the new pins, in order, without duplicates (of `existing` or of each other).
pub fn merge_pins(existing: &[Pin], new: Vec<Pin>) -> Vec<Pin> {
    let mut all = existing.to_vec();
    for pin in new {
        add_pin(&mut all, pin);
    }
    all
}

/// `%APPDATA%\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar`, where explorer keeps the taskbar pins.
pub fn taskbar_dir() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"))
}

/// The pins of the `.lnk` files in `dir`, in file name order (case-insensitive: the order an NTFS listing has; explorer
/// keeps its own order elsewhere [U]). A missing folder is no pins; a link that cannot be read or parsed is skipped.
pub fn read_taskbar_pins(dir: &Path, env: &dyn Fn(&str) -> Option<String>) -> io::Result<Vec<Pin>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) && p.is_file())
        .collect();
    files.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    let mut pins = Vec::with_capacity(files.len());
    for file in files {
        // A shell link is a few KB; a megabyte is not a link.
        let bytes = match std::fs::metadata(&file) {
            Ok(m) if m.len() <= 1 << 20 => std::fs::read(&file),
            Ok(_) => continue,
            Err(e) => Err(e),
        };
        match bytes.ok().as_deref().and_then(lnk::parse) {
            Some(link) => pins.push(pin_from_link(&file, &link, env)),
            None => log::warn!("pin import: cannot read {}", file.display()),
        }
    }
    Ok(pins)
}

/// What `import_once` did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Import {
    /// The import ran earlier (`dock.pins_imported`); nothing was read or written.
    pub already_done: bool,
    /// Pins added to `dock.pinned`.
    pub added: usize,
}

/// The first-start import of the taskbar pins: while `dock.pins_imported` is false, appends the pins of `dir` to
/// `dock.pinned` (pins already there are not doubled) and sets `dock.pins_imported`. The check, the folder read and the
/// write sit in one `dbb_config::update`, so it reads the file again right before it writes. When the folder cannot be
/// read the flag stays false and the next start tries again. A broken `settings.json` is an `Err` (never overwritten).
pub fn import_once(settings_file: &Path, dir: Option<&Path>, env: &dyn Fn(&str) -> Option<String>) -> Result<Import, dbb_config::Error> {
    let mut out = Import::default();
    dbb_config::update(settings_file, |s: &mut Settings| {
        if s.dock.pins_imported {
            out.already_done = true;
            return;
        }
        let read = match dir {
            Some(d) => read_taskbar_pins(d, env),
            None => Ok(Vec::new()),
        };
        match read {
            Ok(new) => {
                let merged = merge_pins(&s.dock.pinned, new);
                out.added = merged.len() - s.dock.pinned.len();
                s.dock.pinned = merged;
                s.dock.pins_imported = true;
            }
            Err(e) => log::warn!("pin import: cannot read the taskbar folder: {e}"),
        }
    })?;
    Ok(out)
}

/// Writes the pin of `app` (no-op when pinned already or when the app cannot be pinned).
pub fn pin_app(settings_file: &Path, app: &AppRef) -> Result<(), dbb_config::Error> {
    let Some(pin) = pin_from_app(app) else { return Ok(()) };
    dbb_config::update(settings_file, |s| {
        add_pin(&mut s.dock.pinned, pin);
    })
    .map(|_| ())
}

/// Removes the pin of `app` from `dock.pinned`.
pub fn unpin_app(settings_file: &Path, app: &AppRef) -> Result<(), dbb_config::Error> {
    let Some(pin) = pin_from_app(app) else { return Ok(()) };
    dbb_config::update(settings_file, |s| {
        remove_pin(&mut s.dock.pinned, &pin);
    })
    .map(|_| ())
}

/// Moves pinned item `from` to place `to` in `dock.pinned` (`dock::items::reorder_pins`; the places are those of the
/// pinned items the dock shows). `expected` are the keys of those items as the dock saw them: when the file's pins are
/// no longer exactly those, nothing moves. The pins as saved after a move, `None` when nothing moved.
pub fn reorder_app(settings_file: &Path, expected: &[String], from: usize, to: usize) -> Result<Option<Vec<Pin>>, dbb_config::Error> {
    let mut moved = false;
    let saved = dbb_config::update(settings_file, |s| {
        moved = crate::dock::items::reorder_pins(&mut s.dock.pinned, expected, from, to);
    })?;
    Ok(moved.then_some(saved.dock.pinned))
}

/// The process environment, for `import_once` and `read_taskbar_pins`.
pub fn process_env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

#[cfg(test)]
mod tests {
    use super::super::lnk::tests::LinkBuilder;
    use super::*;

    fn env(name: &str) -> Option<String> {
        (name == "WINDIR").then(|| r"C:\Windows".to_string())
    }

    fn app(aumid: Option<&str>, path: Option<&str>) -> AppRef {
        AppRef { aumid: aumid.map(Into::into), image_path: path.map(Into::into), name: Some("App".into()), windows: Vec::new() }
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
        std::fs::write(dir.join("zeta.LNK"), LinkBuilder { id_list: true, local_path: Some(r"C:\z\zeta.exe"), unicode_info: true, args: Some("-x"), ..Default::default() }.build()).unwrap();
        std::fs::write(dir.join("Alpha.lnk"), LinkBuilder { id_list: true, aumid: Some("Pkg_8we!App"), ..Default::default() }.build()).unwrap();
        std::fs::write(dir.join("File Explorer.lnk"), LinkBuilder { id_list: true, ..Default::default() }.build()).unwrap();
        std::fs::write(dir.join("desktop.ini"), "[.ShellClassInfo]").unwrap();
        std::fs::write(dir.join("broken.lnk"), b"garbage").unwrap();
    }

    #[test]
    fn link_with_aumid_and_target_keeps_both() {
        let link = ParsedLink { target: Some(r"%WINDIR%\a.exe".into()), args: Some("-p".into()), name: None, aumid: Some("Disc.Ord".into()) };
        let pin = pin_from_link(Path::new(r"C:\x\Discord.lnk"), &link, &env);
        assert_eq!(pin, Pin { aumid: Some("Disc.Ord".into()), path: Some(r"C:\Windows\a.exe".into()), args: Some("-p".into()), name: Some("Discord".into()) });
    }

    #[test]
    fn packaged_link_is_pinned_by_aumid_only() {
        let link = ParsedLink { target: Some(r"C:\Program Files\WindowsApps\p\a.exe".into()), args: Some("x".into()), name: None, aumid: Some("Pkg!App".into()) };
        let pin = pin_from_link(Path::new("Terminal.lnk"), &link, &env);
        assert_eq!((pin.aumid.as_deref(), pin.path, pin.args), (Some("Pkg!App"), None, None));
    }

    #[test]
    fn link_without_identity_is_pinned_by_the_link_path() {
        let pin = pin_from_link(Path::new(r"C:\t\File Explorer.lnk"), &ParsedLink::default(), &env);
        assert_eq!(pin.path.as_deref(), Some(r"C:\t\File Explorer.lnk"));
        assert_eq!(pin.name.as_deref(), Some("File Explorer"));
    }

    #[test]
    fn app_pins_follow_the_launch_rules() {
        let p = pin_from_app(&app(Some("Pkg!App"), Some(r"C:\Program Files\WindowsApps\a.exe"))).unwrap();
        assert_eq!((p.aumid.as_deref(), p.path), (Some("Pkg!App"), None));
        let p = pin_from_app(&app(Some("Disc.Ord"), Some(r"C:\d\d.exe"))).unwrap();
        assert_eq!((p.aumid.as_deref(), p.path.as_deref()), (Some("Disc.Ord"), Some(r"C:\d\d.exe")));
        assert!(pin_from_app(&app(None, None)).is_none());
    }

    #[test]
    fn same_app_matches_by_aumid_or_path_ignoring_case() {
        let a = Pin { aumid: Some("X.Y".into()), path: Some(r"C:\a\b.exe".into()), ..Pin::default() };
        assert!(same_app(&a, &Pin { aumid: Some("x.y".into()), ..Pin::default() }));
        assert!(same_app(&a, &Pin { path: Some("c:/A/B.EXE".into()), ..Pin::default() }));
        assert!(!same_app(&a, &Pin { aumid: Some("other".into()), path: Some(r"C:\c.exe".into()), ..Pin::default() }));
        assert!(!same_app(&Pin::default(), &Pin::default()));
    }

    #[test]
    fn add_remove_and_find() {
        let mut pins = Vec::new();
        let a = app(None, Some(r"C:\a.exe"));
        assert!(find_pin(&pins, &a).is_none());
        assert!(add_pin(&mut pins, pin_from_app(&a).unwrap()));
        assert!(!add_pin(&mut pins, pin_from_app(&app(None, Some(r"c:\A.EXE"))).unwrap()));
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
        assert_eq!((pins[2].path.as_deref(), pins[2].args.as_deref()), (Some(r"C:\z\zeta.exe"), Some("-x")));
        assert!(read_taskbar_pins(&s.0.join("missing"), &env).unwrap().is_empty());
    }

    #[test]
    fn import_runs_once_keeps_existing_pins_and_sets_the_flag() {
        let s = Scratch::new("import");
        let links = s.0.join("TaskBar");
        std::fs::create_dir_all(&links).unwrap();
        write_links(&links);
        let settings = s.0.join("settings.json");
        // The user pinned zeta by hand before the import ran.
        dbb_config::update(&settings, |c| c.dock.pinned.push(Pin { path: Some(r"c:\z\ZETA.exe".into()), ..Pin::default() })).unwrap();

        let first = import_once(&settings, Some(&links), &env).unwrap();
        assert_eq!(first, Import { already_done: false, added: 2 });
        let cfg = dbb_config::load(&settings).unwrap().settings;
        assert!(cfg.dock.pins_imported);
        assert_eq!(cfg.dock.pinned.len(), 3);
        assert_eq!(cfg.dock.pinned[0].path.as_deref(), Some(r"c:\z\ZETA.exe"));

        // Once: a changed folder and a second call change nothing.
        std::fs::write(links.join("New.lnk"), LinkBuilder { local_path: Some(r"C:\n\new.exe"), ..Default::default() }.build()).unwrap();
        let again = import_once(&settings, Some(&links), &env).unwrap();
        assert_eq!(again, Import { already_done: true, added: 0 });
        assert_eq!(dbb_config::load(&settings).unwrap().settings, cfg);
    }

    #[test]
    fn import_with_no_folder_still_sets_the_flag_and_a_read_error_does_not() {
        let s = Scratch::new("noimport");
        let settings = s.0.join("settings.json");
        assert_eq!(import_once(&settings, None, &env).unwrap(), Import { already_done: false, added: 0 });
        assert!(dbb_config::load(&settings).unwrap().settings.dock.pins_imported);

        // A file where the folder should be: reading it fails (not NotFound), so the flag stays false.
        let other = s.0.join("other.json");
        let not_a_dir = s.0.join("file");
        std::fs::write(&not_a_dir, "x").unwrap();
        assert_eq!(import_once(&other, Some(&not_a_dir), &env).unwrap().added, 0);
        assert!(!dbb_config::load(&other).unwrap().settings.dock.pins_imported);
    }

    #[test]
    fn pin_and_unpin_write_dock_pinned() {
        let s = Scratch::new("pin");
        let settings = s.0.join("settings.json");
        let a = app(Some("Disc.Ord"), Some(r"C:\d\d.exe"));
        pin_app(&settings, &a).unwrap();
        pin_app(&settings, &a).unwrap();
        assert_eq!(dbb_config::load(&settings).unwrap().settings.dock.pinned.len(), 1);
        // The window reports another path casing and no AUMID: still the same app.
        unpin_app(&settings, &app(None, Some(r"c:\D\D.exe"))).unwrap();
        assert!(dbb_config::load(&settings).unwrap().settings.dock.pinned.is_empty());
    }

    #[test]
    fn reorder_writes_the_new_order_and_refuses_a_changed_file() {
        let s = Scratch::new("reorder");
        let settings = s.0.join("settings.json");
        for p in ["a", "b", "c"] {
            dbb_config::update(&settings, |c| c.dock.pinned.push(Pin { path: Some(format!(r"C:\{p}.exe")), ..Pin::default() })).unwrap();
        }
        let keys: Vec<String> = crate::dock::items::pin_slots(&dbb_config::load(&settings).unwrap().settings.dock.pinned)
            .into_iter()
            .map(|(_, k)| k)
            .collect();
        let order = |pins: &[Pin]| pins.iter().map(|p| p.path.clone().unwrap()).collect::<Vec<_>>();

        let saved = reorder_app(&settings, &keys, 0, 2).unwrap().expect("moved");
        assert_eq!(order(&saved), [r"C:\b.exe", r"C:\c.exe", r"C:\a.exe"]);
        assert_eq!(order(&dbb_config::load(&settings).unwrap().settings.dock.pinned), order(&saved), "on disk too");

        // The dock still thinks the old order: the file changed under the drag, so nothing moves.
        assert_eq!(reorder_app(&settings, &keys, 0, 1).unwrap(), None);
        assert_eq!(order(&dbb_config::load(&settings).unwrap().settings.dock.pinned), order(&saved));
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
}
