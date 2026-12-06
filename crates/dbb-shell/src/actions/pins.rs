//! Pins: building `dock.pinned` entries (from a running app, from a taskbar link), and the pure list edits. The sync
//! with the Windows taskbar pins is `pin_sync.rs` (`docs/shell-design.md` 9, W6b).

use std::io;
use std::path::{Path, PathBuf};

use dbb_config::Pin;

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
    Some(Pin {
        aumid,
        path,
        args: None,
        name: app.name.clone().filter(|n| !n.is_empty()),
    })
}

/// The pin for one `.lnk` of the taskbar folder. `file` is the link itself; its stem is the pin's name. The AUMID of
/// the link's property store wins as identity; the target stays as the way to start a classic app. A link with
/// neither (File Explorer: its target is a shell item) is pinned by the link's own path, which `ShellExecute` starts
/// like a double click.
pub fn pin_from_link(file: &Path, link: &ParsedLink, env: &dyn Fn(&str) -> Option<String>) -> Pin {
    let name = file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty());
    pin_from_parts(link, name, Some(file), env).unwrap_or_default()
}

/// The pin of a link read from `file` (when it came from one) under `name`. `None` when the link has no AUMID and no
/// target and there is no file to start it by.
pub fn pin_from_parts(
    link: &ParsedLink,
    name: Option<String>,
    file: Option<&Path>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<Pin> {
    let aumid = link.aumid.clone().filter(|a| !a.is_empty());
    let target = link.target.as_deref().map(|t| lnk::expand_env(t, env));
    let mut pin = Pin {
        aumid,
        path: target,
        args: link.args.clone(),
        name,
    };
    if pin.aumid.as_deref().is_some_and(is_packaged) {
        pin.path = None;
        pin.args = None;
    }
    if pin.aumid.is_none() && pin.path.is_none() {
        pin.path = Some(file?.to_string_lossy().into_owned());
        pin.args = None;
    }
    Some(pin)
}

fn same_ignore_case(a: &str, b: &str) -> bool {
    a.replace('/', "\\")
        .eq_ignore_ascii_case(&b.replace('/', "\\"))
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

/// `%APPDATA%\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar`, where explorer keeps the taskbar pins.
pub fn taskbar_dir() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(
        PathBuf::from(appdata)
            .join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"),
    )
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

/// Writes the pin of `app` (no-op when pinned already or when the app cannot be pinned).
pub fn pin_app(settings_file: &Path, app: &AppRef) -> Result<(), dbb_config::Error> {
    let Some(pin) = pin_from_app(app) else {
        return Ok(());
    };
    dbb_config::update(settings_file, |s| {
        add_pin(&mut s.dock.pinned, pin);
    })
    .map(|_| ())
}

/// Removes the pin of `app` from `dock.pinned`.
pub fn unpin_app(settings_file: &Path, app: &AppRef) -> Result<(), dbb_config::Error> {
    let Some(pin) = pin_from_app(app) else {
        return Ok(());
    };
    dbb_config::update(settings_file, |s| {
        remove_pin(&mut s.dock.pinned, &pin);
    })
    .map(|_| ())
}

/// Moves pinned item `from` to place `to` in `dock.pinned` (`dock::items::reorder_pins`; the places are those of the
/// pinned items the dock shows). `expected` are the keys of those items as the dock saw them: when the file's pins are
/// no longer exactly those, nothing moves. The pins as saved after a move, `None` when nothing moved.
pub fn reorder_app(
    settings_file: &Path,
    expected: &[String],
    from: usize,
    to: usize,
) -> Result<Option<Vec<Pin>>, dbb_config::Error> {
    let mut moved = false;
    let saved = dbb_config::update(settings_file, |s| {
        moved = crate::dock::items::reorder_pins(&mut s.dock.pinned, expected, from, to);
    })?;
    Ok(moved.then_some(saved.dock.pinned))
}

/// The process environment, for `read_taskbar_pins` and the pin sync.
pub fn process_env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

#[cfg(test)]
mod tests;
