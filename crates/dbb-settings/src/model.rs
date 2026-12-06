//! The working copy of the settings and the edits waiting to be written.
//!
//! A control changes the working copy at once (the window shows it) and queues an edit. The queue is written to
//! `settings.json` with `dbb_config::update`, which re-reads the file first and writes only the queued keys, so a key the
//! shell changed meanwhile (a Pin from the dock menu, an Appearance preset) is not overwritten.

use std::path::Path;

use dbb_config::{Error, Settings};

use crate::rows::{get, set, Value};

/// One key and the value to store under it.
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub key: &'static str,
    pub value: Value,
}

/// Edits not written yet, at most one per key (the last wins, in the place of the first).
#[derive(Debug, Default)]
pub struct EditQueue {
    edits: Vec<Edit>,
}

impl EditQueue {
    pub fn push(&mut self, key: &'static str, value: Value) {
        match self.edits.iter_mut().find(|e| e.key == key) {
            Some(e) => e.value = value,
            None => self.edits.push(Edit { key, value }),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.edits.is_empty()
    }

    pub fn take(&mut self) -> Vec<Edit> {
        std::mem::take(&mut self.edits)
    }

    /// Puts edits that failed to write back in front of the newer ones; a newer edit of the same key wins.
    pub fn restore(&mut self, old: Vec<Edit>) {
        let newer = std::mem::replace(&mut self.edits, old);
        for e in newer {
            self.push(e.key, e.value);
        }
    }
}

/// Applies edits to settings.
pub fn apply(s: &mut Settings, edits: &[Edit]) {
    for e in edits {
        set(s, e.key, &e.value);
    }
}

/// Whether the window itself is dark: `glass.scheme`, with Automatic following the Windows app theme (option B cannot read
/// the backdrop, so the shell does the same).
pub fn is_dark(scheme: dbb_config::Scheme, system_dark: bool) -> bool {
    match scheme {
        dbb_config::Scheme::Dark => true,
        dbb_config::Scheme::Light => false,
        dbb_config::Scheme::Auto => system_dark,
    }
}

/// "Reset settings": every key back to its default except the ones that are not preferences. The pinned apps and the flag
/// that stops the taskbar pin import from running again and the pin sync's record stay, and so does `start_at_signin`
/// (it mirrors the registry entry of the guard, which a reset does not touch).
pub fn reset(s: &mut Settings) {
    let mut fresh = Settings::default();
    fresh.dock.pinned = std::mem::take(&mut s.dock.pinned);
    fresh.dock.pins_imported = s.dock.pins_imported;
    fresh.dock.windows_pins = std::mem::take(&mut s.dock.windows_pins);
    fresh.dock.unpinned = std::mem::take(&mut s.dock.unpinned);
    fresh.start_at_signin = s.start_at_signin;
    *s = fresh;
}

/// The settings as the window shows them, and what is waiting to be written.
#[derive(Debug, Default)]
pub struct Model {
    pub settings: Settings,
    pub queue: EditQueue,
}

impl Model {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            queue: EditQueue::default(),
        }
    }

    /// A control changed `key`. The value is clamped as the file would clamp it, stored in the working copy and queued.
    /// Returns false when nothing changed (an unknown key, a wrong kind of value, or the value it already had): then
    /// nothing is queued and no redraw or write follows.
    pub fn change(&mut self, key: &'static str, value: Value) -> bool {
        let before = get(&self.settings, key);
        if !set(&mut self.settings, key, &value) {
            return false;
        }
        let after = get(&self.settings, key);
        if after == before {
            return false;
        }
        if let Some(stored) = after {
            self.queue.push(key, stored);
        }
        true
    }

    /// Writes the queued edits. The working copy becomes what was read back (so it shows what the shell will see) unless
    /// the user changed something again meanwhile. On an error the edits stay queued for the next try.
    pub fn flush(&mut self, path: &Path) -> Result<(), Error> {
        if self.queue.is_empty() {
            return Ok(());
        }
        let edits = self.queue.take();
        match dbb_config::update(path, |s| apply(s, &edits)) {
            Ok(read_back) => {
                if self.queue.is_empty() {
                    self.settings = read_back;
                }
                Ok(())
            }
            Err(e) => {
                self.queue.restore(edits);
                Err(e)
            }
        }
    }

    /// Takes in a change somebody else made to the file. Does nothing while edits are queued (they are written first, and
    /// the next reload sees the result). Returns true when the working copy changed.
    pub fn reload(&mut self, path: &Path) -> Result<bool, Error> {
        if !self.queue.is_empty() {
            return Ok(false);
        }
        let now = dbb_config::load(path)?.settings;
        if now == self.settings {
            return Ok(false);
        }
        self.settings = now;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dbb_config::{atomic_write, load, Pin};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A fresh folder under the system temp dir, removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "dbb-settings-test-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self) -> PathBuf {
            self.0.join("settings.json")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_window_is_dark_by_choice_and_by_the_windows_theme_when_automatic() {
        use dbb_config::Scheme::{Auto, Dark, Light};
        assert!(is_dark(Dark, false) && !is_dark(Light, true));
        assert!(is_dark(Auto, true) && !is_dark(Auto, false));
    }

    #[test]
    fn reset_restores_the_defaults_but_keeps_the_pins_and_the_signin_mirror() {
        let mut s = Settings::default();
        s.dock.icon_px = 90;
        s.glass.scheme = dbb_config::Scheme::Dark;
        s.clock.format = "HH:mm".into();
        s.dock.pinned = vec![Pin {
            path: Some("a.exe".into()),
            ..Pin::default()
        }];
        s.dock.pins_imported = true;
        s.dock.windows_pins = vec!["path:a.exe".into()];
        s.dock.unpinned = vec!["path:b.exe".into()];
        s.start_at_signin = true;
        reset(&mut s);
        let mut want = Settings::default();
        want.dock.pinned = vec![Pin {
            path: Some("a.exe".into()),
            ..Pin::default()
        }];
        want.dock.pins_imported = true;
        want.dock.windows_pins = vec!["path:a.exe".into()];
        want.dock.unpinned = vec!["path:b.exe".into()];
        want.start_at_signin = true;
        assert_eq!(s, want);
    }

    #[test]
    fn a_change_updates_the_working_copy_and_queues_the_clamped_value() {
        let mut m = Model::default();
        assert!(m.change("dock.icon_px", Value::Num(5000.0)));
        assert_eq!(m.settings.dock.icon_px, 112);
        assert_eq!(
            m.queue.take(),
            [Edit {
                key: "dock.icon_px",
                value: Value::Num(112.0)
            }]
        );
    }

    #[test]
    fn a_change_that_changes_nothing_queues_nothing() {
        let mut m = Model::default();
        assert!(!m.change("dock.label", Value::Bool(true)), "already true");
        assert!(!m.change("dock.label", Value::Num(1.0)), "wrong kind");
        assert!(!m.change("nope", Value::Bool(true)));
        // The slider re-reports the same value every frame: it must not queue again.
        assert!(m.change("dock.icon_px", Value::Num(70.0)));
        assert!(
            !m.change("dock.icon_px", Value::Num(70.2)),
            "rounds to the same pixel"
        );
        assert!(m.queue.take().len() == 1);
    }

    #[test]
    fn the_queue_keeps_one_edit_per_key_and_the_newest_value() {
        let mut q = EditQueue::default();
        q.push("dock.icon_px", Value::Num(60.0));
        q.push("dock.label", Value::Bool(false));
        q.push("dock.icon_px", Value::Num(64.0));
        let e = q.take();
        assert_eq!(
            e.iter().map(|e| e.key).collect::<Vec<_>>(),
            ["dock.icon_px", "dock.label"]
        );
        assert_eq!(e[0].value, Value::Num(64.0));
        assert!(q.is_empty());
    }

    #[test]
    fn restored_edits_go_in_front_and_lose_to_newer_ones() {
        let mut q = EditQueue::default();
        q.push("dock.icon_px", Value::Num(60.0));
        q.push("dock.label", Value::Bool(false));
        let failed = q.take();
        q.push("dock.icon_px", Value::Num(70.0));
        q.push("monitors", Value::Name("primary".into()));
        q.restore(failed);
        let e = q.take();
        assert_eq!(
            e.iter().map(|e| e.key).collect::<Vec<_>>(),
            ["dock.icon_px", "dock.label", "monitors"]
        );
        assert_eq!(e[0].value, Value::Num(70.0));
    }

    #[test]
    fn flush_writes_only_the_queued_keys_and_keeps_what_the_shell_wrote_meanwhile() {
        let s = Scratch::new();
        let path = s.file();
        atomic_write(&path, r#"{"future": 1, "dock": {"icon_px": 70}}"#).unwrap();
        let mut m = Model::new(load(&path).unwrap().settings);
        // The shell pins an app after the window loaded the file.
        atomic_write(
            &path,
            r#"{"future": 1, "dock": {"icon_px": 70, "pinned": [{"path": "a.exe"}]}}"#,
        )
        .unwrap();

        assert!(m.change("dock.label", Value::Bool(false)));
        m.flush(&path).unwrap();
        assert!(m.queue.is_empty());

        let on_disk = load(&path).unwrap().settings;
        assert!(!on_disk.dock.label);
        assert_eq!(on_disk.dock.icon_px, 70);
        assert_eq!(
            on_disk.dock.pinned,
            [Pin {
                path: Some("a.exe".into()),
                ..Pin::default()
            }]
        );
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("\"future\""),
            "unknown keys stay"
        );
        assert_eq!(
            m.settings, on_disk,
            "the working copy shows what was read back"
        );
    }

    #[test]
    fn a_failed_flush_keeps_the_edits_for_the_next_try() {
        let s = Scratch::new();
        let path = s.file();
        atomic_write(&path, "{ \"dock\": ").unwrap();
        let mut m = Model::default();
        assert!(m.change("dock.label", Value::Bool(false)));
        assert!(m.flush(&path).is_err());
        assert!(!m.queue.is_empty());
        assert!(
            !m.settings.dock.label,
            "the window still shows the user's choice"
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "{ \"dock\": ",
            "a broken file is never overwritten"
        );

        atomic_write(&path, "{}").unwrap();
        m.flush(&path).unwrap();
        assert!(!load(&path).unwrap().settings.dock.label);
    }

    #[test]
    fn reload_takes_in_a_change_of_the_file_unless_edits_are_waiting() {
        let s = Scratch::new();
        let path = s.file();
        let mut m = Model::default();
        assert!(
            !m.reload(&path).unwrap(),
            "no file: the defaults, no change"
        );
        atomic_write(&path, r#"{"glass": {"scheme": "dark"}}"#).unwrap();
        assert!(m.reload(&path).unwrap());
        assert_eq!(m.settings.glass.scheme, dbb_config::Scheme::Dark);
        assert!(!m.reload(&path).unwrap(), "same file again");

        assert!(m.change("dock.label", Value::Bool(false)));
        atomic_write(&path, r#"{"glass": {"scheme": "light"}}"#).unwrap();
        assert!(!m.reload(&path).unwrap(), "held back while an edit waits");
        assert_eq!(m.settings.glass.scheme, dbb_config::Scheme::Dark);
        m.flush(&path).unwrap();
        assert_eq!(
            m.settings.glass.scheme,
            dbb_config::Scheme::Light,
            "the flush read the file back"
        );
    }
}
