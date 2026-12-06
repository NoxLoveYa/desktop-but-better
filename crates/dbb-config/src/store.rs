//! The file: where it lives, atomic write, read-modify-write of one key, reload for the watch.

use std::fmt;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::json::{apply_changes, changed_keys, parse, Parsed};
use crate::Settings;

/// Why a read or a write failed. A bad value is never an error (it is a warning in `Parsed`).
#[derive(Debug)]
pub enum Error {
    Io {
        path: PathBuf,
        source: io::Error,
    },
    /// The text is not JSON (a hand edit in progress, a truncated file).
    Json(String),
    /// The text is JSON but not an object.
    NotObject,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Error::Json(e) => write!(f, "settings.json is not valid JSON: {e}"),
            Error::NotObject => f.write_str("settings.json: expected an object"),
        }
    }
}

impl std::error::Error for Error {}

/// `%LOCALAPPDATA%\desktop-but-better` (the data folder of phase 1), `None` when `LOCALAPPDATA` is not set. This is
/// the folder the shell watches.
pub fn settings_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("desktop-but-better"))
}

/// `settings_dir()\settings.json`.
pub fn settings_path() -> Option<PathBuf> {
    settings_dir().map(|d| d.join("settings.json"))
}

fn io_err(path: &Path, source: io::Error) -> Error {
    Error::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// Reads and parses the file. A missing file gives the defaults (no warnings). A file that is not a JSON object is
/// an `Err`; the caller keeps what it has (reload) or starts with the defaults (first start).
pub fn load(path: &Path) -> Result<Parsed, Error> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Parsed {
            settings: Settings::default(),
            warnings: Vec::new(),
        }),
        Err(e) => Err(io_err(path, e)),
    }
}

/// Writes `text` to a temp file next to `path` (named after the process, so two writers never share one), flushes it
/// to disk and renames it over `path`. A reader sees the old file or the new one, never half of it. Creates the
/// folder.
pub fn atomic_write(path: &Path, text: &str) -> Result<(), Error> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| io_err(dir, e))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "settings.json".into());
    let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(io_err(path, e));
    }
    Ok(())
}

/// Re-reads the file, applies `f`, writes it back atomically and returns the settings as they read back. Only the
/// keys `f` changed are written (a missing file or key stays missing while `f` leaves it at its default); everything
/// else in the file, unknown keys included, stays as it was. A file that exists but is not a JSON object is left
/// alone and the call fails (the user may be mid-edit; never overwrite it). Nothing is written when the text does not
/// change, so a no-op never wakes the other process.
///
/// This is "each re-reads before it writes one key" of 7.1. Two writers can still race between the read and the
/// rename; the loser's key is lost, which is acceptable for a UI setting.
pub fn update(path: &Path, f: impl FnOnce(&mut Settings)) -> Result<Settings, Error> {
    let old_text = match std::fs::read_to_string(path) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(io_err(path, e)),
    };
    let (before, mut root) = match &old_text {
        Some(t) => {
            let parsed = parse(t)?;
            let Ok(Value::Object(root)) = serde_json::from_str::<Value>(t) else {
                return Err(Error::NotObject);
            };
            (parsed.settings, root)
        }
        None => (Settings::default(), serde_json::Map::new()),
    };
    let mut settings = before.clone();
    f(&mut settings);
    // Only the keys `f` changed go into the file; defaults the file does not mention stay unwritten.
    apply_changes(&mut root, &before, &settings);
    // No file and nothing to say: no file (the defaults are the file).
    if old_text.is_none() && root.is_empty() {
        return Ok(settings);
    }
    let mut text = serde_json::to_string_pretty(&Value::Object(root)).unwrap_or_default();
    text.push('\n');
    if old_text.as_deref() != Some(text.as_str()) {
        atomic_write(path, &text)?;
    }
    Ok(parse(&text)?.settings)
}

/// The shell's reaction to a change notification: re-read the file; when the settings differ from `current`,
/// replace `current` and return the dotted keys that changed (empty = nothing to apply, e.g. the notification was for
/// another file in the folder). On an error `current` stays and the error is returned (log it, wait for the next
/// notification).
pub fn reload(path: &Path, current: &mut Settings) -> Result<Vec<String>, Error> {
    let new = load(path)?.settings;
    let keys = changed_keys(current, &new);
    if !keys.is_empty() {
        *current = new;
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HoverEffect, Pin};
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A fresh folder under the system temp dir, removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "dbb-config-test-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self) -> PathBuf {
            self.0.join("sub").join("settings.json")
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

    #[test]
    fn missing_file_loads_the_defaults() {
        let s = Scratch::new();
        let p = load(&s.file()).unwrap();
        assert_eq!(p.settings, Settings::default());
        assert!(p.warnings.is_empty());
    }

    #[test]
    fn atomic_write_creates_the_folder_replaces_the_file_and_leaves_no_temp() {
        let s = Scratch::new();
        let path = s.file();
        atomic_write(&path, "one").unwrap();
        atomic_write(&path, "two").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
        assert_eq!(names(path.parent().unwrap()), ["settings.json"]);
    }

    #[test]
    fn failed_write_leaves_the_old_file_and_no_temp() {
        let s = Scratch::new();
        let path = s.file();
        atomic_write(&path, "old").unwrap();
        // A directory in the place of the target makes the rename fail.
        let blocked = path.parent().unwrap().join("blocked");
        std::fs::create_dir(&blocked).unwrap();
        assert!(atomic_write(&blocked, "new").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
        assert_eq!(names(path.parent().unwrap()), ["blocked", "settings.json"]);
    }

    #[test]
    fn update_creates_the_file_and_round_trips() {
        let s = Scratch::new();
        let path = s.file();
        let out = update(&path, |c| {
            c.dock.hover_effect = HoverEffect::None;
            c.dock.pinned.push(Pin {
                path: Some("a.exe".into()),
                ..Pin::default()
            });
        })
        .unwrap();
        assert_eq!(out.dock.hover_effect, HoverEffect::None);
        assert_eq!(load(&path).unwrap().settings, out);
        assert_eq!(names(path.parent().unwrap()), ["settings.json"]);
    }

    #[test]
    fn update_changes_one_key_and_keeps_the_rest_including_unknown_keys() {
        let s = Scratch::new();
        let path = s.file();
        atomic_write(&path, r#"{"future": [1, 2], "dock": {"icon_px": 70, "sparkle": true}, "glass": {"scheme": "dark"}}"#).unwrap();
        let out = update(&path, |c| c.dock.label = false).unwrap();
        assert_eq!(out.dock.icon_px, 70);
        assert!(!out.dock.label);
        let text = std::fs::read_to_string(&path).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["future"], serde_json::json!([1, 2]));
        assert_eq!(v["dock"]["sparkle"], true);
        assert_eq!(v["dock"]["icon_px"], 70);
        assert_eq!(v["dock"]["label"], false);
        assert_eq!(v["glass"]["scheme"], "dark");
    }

    #[test]
    fn update_with_no_change_does_not_rewrite() {
        let s = Scratch::new();
        let path = s.file();
        update(&path, |c| c.dock.label = false).unwrap();
        let first = std::fs::metadata(&path).unwrap().modified().unwrap();
        // Same text: the file must not be replaced (a replace would give it a new modified time).
        update(&path, |_| {}).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), first);
    }

    #[test]
    fn update_with_nothing_to_say_creates_no_file() {
        let s = Scratch::new();
        let path = s.file();
        let out = update(&path, |_| {}).unwrap();
        assert_eq!(out, Settings::default());
        assert!(!path.exists());
        // Setting a key to the value it already has (its default) is nothing either.
        update(&path, |c| c.dock.icon_px = 56).unwrap();
        assert!(!path.exists());
    }

    /// The settings hygiene rule: a write holds the keys that changed, plus what the file already held. No default is
    /// written just because the program ran.
    #[test]
    fn update_writes_only_the_changed_keys() {
        let s = Scratch::new();
        let path = s.file();
        update(&path, |c| {
            c.dock.pinned.push(Pin {
                path: Some("a.exe".into()),
                ..Pin::default()
            })
        })
        .unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"dock": {"pinned": [{"path": "a.exe"}]}})
        );

        // A second key joins; the first stays; the sections the program never touched do not appear.
        update(&path, |c| c.top_bar.scale = 0.9).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"dock": {"pinned": [{"path": "a.exe"}]}, "top_bar": {"scale": 0.9}})
        );

        // A key the file holds at its default stays; a key that goes back to its default is written, not removed.
        atomic_write(&path, r#"{"dock": {"icon_px": 56}}"#).unwrap();
        update(&path, |c| c.dock.label = false).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"dock": {"icon_px": 56, "label": false}})
        );
        update(&path, |c| c.dock.label = true).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"dock": {"icon_px": 56, "label": true}})
        );
    }

    #[test]
    fn update_replaces_a_section_that_is_not_an_object() {
        let s = Scratch::new();
        let path = s.file();
        atomic_write(&path, r#"{"dock": 5, "extra": true}"#).unwrap();
        update(&path, |c| c.dock.label = false).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"dock": {"label": false}, "extra": true})
        );
    }

    /// A file with the old `ui.scale` keeps it (ignored for the dock); the migration reaches the top bar only.
    #[test]
    fn update_keeps_the_legacy_ui_scale_in_the_file() {
        let s = Scratch::new();
        let path = s.file();
        atomic_write(&path, r#"{"ui": {"scale": 1.0}}"#).unwrap();
        let out = update(&path, |c| c.dock.label = false).unwrap();
        assert_eq!((out.top_bar.scale, out.dock.scale), (1.0, 0.6));
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"ui": {"scale": 1.0}, "dock": {"label": false}})
        );
    }

    #[test]
    fn update_refuses_to_overwrite_a_broken_file() {
        let s = Scratch::new();
        let path = s.file();
        atomic_write(&path, "{ \"dock\": ").unwrap();
        assert!(matches!(
            update(&path, |c| c.dock.label = false),
            Err(Error::Json(_))
        ));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ \"dock\": ");
        atomic_write(&path, "[1]").unwrap();
        assert!(matches!(update(&path, |_| {}), Err(Error::NotObject)));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[1]");
    }

    #[test]
    fn update_normalises_a_value_the_caller_set_out_of_range() {
        let s = Scratch::new();
        let out = update(&s.file(), |c| c.dock.icon_px = 5000).unwrap();
        assert_eq!(out.dock.icon_px, 112);
    }

    #[test]
    fn reload_reports_the_changed_keys_and_keeps_current_on_error() {
        let s = Scratch::new();
        let path = s.file();
        let mut current = Settings::default();
        // Missing file: defaults, nothing changed.
        assert!(reload(&path, &mut current).unwrap().is_empty());

        atomic_write(
            &path,
            r#"{"dock": {"icon_px": 64}, "start_at_signin": true}"#,
        )
        .unwrap();
        assert_eq!(
            reload(&path, &mut current).unwrap(),
            ["dock.icon_px", "start_at_signin"]
        );
        assert_eq!(current.dock.icon_px, 64);
        // Same content again (a notification for another file in the folder): nothing.
        assert!(reload(&path, &mut current).unwrap().is_empty());

        atomic_write(&path, r#"{"dock": {"icon_px": 6"#).unwrap();
        assert!(reload(&path, &mut current).is_err());
        assert_eq!(current.dock.icon_px, 64);
    }
}
