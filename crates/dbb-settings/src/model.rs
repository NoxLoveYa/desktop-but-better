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
mod tests;
