//! The remembered order of the tray icons (docs/shell-design.md 6.5).
//!
//! Apps add their icons in whatever order they start, and after a restart of the host every app adds again at once, so the
//! order of arrival is not stable. [`OrderBook`] keeps a list of icon identities, in the order the row shows them, that
//! the host saves and loads: an icon whose identity is in the list takes that place, a new one goes after the known ones and
//! is appended. Pure: no file and no handle here (the shell reads and writes the text, `dbb-shell` `tray::order_file`).
//!
//! **Identity** ([`Identity::of`]) is never a window handle or a process id (they change every run): the icon's GUID when
//! the app gave one, else the path of the owner process's executable (compared without case) and the `uID`. An icon
//! whose executable is unknown has no identity and is not remembered.

use std::collections::HashSet;

use super::table::IconKey;
use serde_json::{json, Map, Value};

/// Entries kept at most; past it the one seen least recently is dropped.
pub const MAX_ENTRIES: usize = 128;
/// Entries of a file looked at most (a file of junk is not parsed to its end); a valid list is never this long.
const MAX_PARSED: usize = 4 * MAX_ENTRIES;
/// A file larger than this is not read (128 entries are a few tens of kilobytes).
pub const MAX_FILE_BYTES: u64 = 1 << 20;
/// Format of the file, written as `"version"`. Reading ignores it for now.
const FILE_VERSION: u64 = 1;

/// What an icon is across runs.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Identity {
    Guid([u8; 16]),
    /// `path` is lower case.
    Exe {
        path: String,
        uid: u32,
    },
}

impl Identity {
    /// The identity of an icon with `key` and `uID` `uid`, owned by a process whose executable is `exe`. The GUID wins when
    /// the icon has one. `None`: no GUID and no known executable.
    pub fn of(key: &IconKey, uid: u32, exe: Option<&str>) -> Option<Self> {
        match key {
            IconKey::Guid(g) => Some(Self::Guid(*g)),
            IconKey::Id { .. } => exe.filter(|p| !p.is_empty()).map(|p| Self::Exe {
                path: p.to_lowercase(),
                uid,
            }),
        }
    }

    fn to_value(&self, seen: u64) -> Value {
        match self {
            Self::Guid(g) => {
                let hex: String = g.iter().map(|b| format!("{b:02x}")).collect();
                json!({ "guid": hex, "seen": seen })
            }
            Self::Exe { path, uid } => json!({ "exe": path, "uid": uid, "seen": seen }),
        }
    }

    /// An entry of the file; `None` for one that is not an identity.
    fn from_entry(e: &Map<String, Value>) -> Option<Self> {
        if let Some(hex) = e.get("guid").and_then(Value::as_str) {
            return parse_guid(hex).map(Self::Guid);
        }
        let path = e.get("exe")?.as_str().filter(|p| !p.is_empty())?;
        let uid = u32::try_from(e.get("uid")?.as_u64()?).ok()?;
        Some(Self::Exe {
            path: path.to_lowercase(),
            uid,
        })
    }
}

pub(super) fn parse_guid(hex: &str) -> Option<[u8; 16]> {
    if hex.len() != 32 || !hex.is_ascii() {
        return None;
    }
    let mut g = [0u8; 16];
    for (i, b) in g.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(g)
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct Entry {
    id: Identity,
    /// Counter value at the last time the icon was seen (higher: more recent).
    seen: u64,
}

/// The identities in the order the row shows them. The position in the list is the rank.
#[derive(Clone, Default, Debug)]
pub struct OrderBook {
    entries: Vec<Entry>,
    tick: u64,
    /// The list changed (an identity came or went) since it was last taken for saving.
    dirty: bool,
}

impl OrderBook {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The place of `id` in the list (0 first), `None` when it is not remembered.
    pub fn rank(&self, id: &Identity) -> Option<usize> {
        self.entries.iter().position(|e| &e.id == id)
    }

    /// An icon with identity `id` is here now. A remembered one keeps its place (and counts as seen just now, in memory
    /// only); a new one goes last and the list is dirty. The 129th entry makes the least recently seen one leave.
    pub fn note(&mut self, id: Identity) {
        self.tick += 1;
        if let Some(i) = self.rank(&id) {
            self.entries[i].seen = self.tick;
            return;
        }
        self.entries.push(Entry {
            id,
            seen: self.tick,
        });
        self.dirty = true;
        self.evict();
    }

    fn evict(&mut self) {
        while self.entries.len() > MAX_ENTRIES {
            if let Some(at) = (0..self.entries.len()).min_by_key(|&i| self.entries[i].seen) {
                self.entries.remove(at);
            }
        }
    }

    /// The list changed since the last [`take_dirty`](Self::take_dirty).
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// The text to save when the list changed (and the list is clean again), else `None`.
    pub fn take_dirty(&mut self) -> Option<String> {
        self.dirty.then(|| {
            self.dirty = false;
            self.to_json()
        })
    }

    /// The file's text: `{"version": 1, "icons": [{"guid": ..} | {"exe": .., "uid": ..}, ..]}` in rank order.
    pub fn to_json(&self) -> String {
        let icons: Vec<Value> = self.entries.iter().map(|e| e.id.to_value(e.seen)).collect();
        let mut text =
            serde_json::to_string_pretty(&json!({ "version": FILE_VERSION, "icons": icons }))
                .unwrap_or_default();
        text.push('\n');
        text
    }

    /// Reads the file's text. Not a JSON object with an `icons` array is an `Err`; an entry that is not an identity is
    /// skipped, a repeated one is dropped, a list past [`MAX_ENTRIES`] loses its least recently seen, and only the first
    /// `4 * MAX_ENTRIES` entries are looked at. The result is clean.
    pub fn from_json(text: &str) -> Result<Self, String> {
        let root: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let icons = root
            .get("icons")
            .and_then(Value::as_array)
            .ok_or("expected an object with an \"icons\" array")?;
        let mut book = Self::default();
        let mut known = HashSet::new();
        for e in icons.iter().take(MAX_PARSED).filter_map(Value::as_object) {
            let Some(id) = Identity::from_entry(e) else {
                continue;
            };
            if !known.insert(id.clone()) {
                continue;
            }
            let seen = e.get("seen").and_then(Value::as_u64).unwrap_or(0);
            book.tick = book.tick.max(seen);
            book.entries.push(Entry { id, seen });
        }
        book.evict();
        Ok(book)
    }
}

#[cfg(test)]
mod tests;
