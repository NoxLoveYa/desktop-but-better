//! The jump list cache of `dbb-jump` (`docs/dock-extras.md` 3.8): per AppID what was read, with the write times of the
//! two files it came from. A request whose files have the same write times is answered from here; a changed write time,
//! a removal or the 33rd AppID (least recently used first) drops an entry. Nothing watches the folders. Pure.

use std::sync::Arc;

use dbb_win::jumplist::appid::Stamp;

/// The most AppIDs held.
pub const CAPACITY: usize = 32;

struct Entry<T> {
    /// The AppID in lower case (the file name hash ignores case, so two spellings are one list).
    key: String,
    stamp: Stamp,
    value: Arc<T>,
    used: u64,
}

pub struct Cache<T> {
    entries: Vec<Entry<T>>,
    clock: u64,
}

impl<T> Default for Cache<T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            clock: 0,
        }
    }
}

impl<T> Cache<T> {
    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    fn position(&self, app_id: &str) -> Option<usize> {
        let key = app_id.to_lowercase();
        self.entries.iter().position(|e| e.key == key)
    }

    /// The entry of `app_id` when it was read at the write times `stamp`. An entry read at other times is dropped (it is
    /// out of date for good).
    pub fn get(&mut self, app_id: &str, stamp: Stamp) -> Option<Arc<T>> {
        let at = self.position(app_id)?;
        if self.entries[at].stamp != stamp {
            self.entries.remove(at);
            return None;
        }
        let used = self.tick();
        self.entries[at].used = used;
        Some(self.entries[at].value.clone())
    }

    /// Stores what was read for `app_id` at `stamp`, replacing its entry; the least recently used entry goes when the
    /// cache is full.
    pub fn put(&mut self, app_id: &str, stamp: Stamp, value: Arc<T>) {
        if let Some(at) = self.position(app_id) {
            self.entries.remove(at);
        }
        if self.entries.len() >= CAPACITY {
            if let Some(oldest) = (0..self.entries.len()).min_by_key(|&i| self.entries[i].used) {
                self.entries.remove(oldest);
            }
        }
        let used = self.tick();
        self.entries.push(Entry {
            key: app_id.to_lowercase(),
            stamp,
            value,
            used,
        });
    }

    /// Drops the entry of `app_id` (an item was removed from its list).
    pub fn remove(&mut self, app_id: &str) {
        if let Some(at) = self.position(app_id) {
            self.entries.remove(at);
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

#[cfg(test)]
mod tests;
