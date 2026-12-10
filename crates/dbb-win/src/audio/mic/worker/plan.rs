//! The pure rules of the capture session watch: which watched sessions stay when a session came or went, and when a
//! process lookup can be reused. Core Audio reports "a session was created" or "a session disconnected" without saying
//! which one, so the worker lists the sessions again and compares by instance identifier, touching only the difference.

use std::collections::HashMap;

use crate::audio::app::Process;

/// What to do with the watched sessions after a new listing.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Plan {
    /// Indexes into the watched list whose session is gone, ascending.
    pub drop: Vec<usize>,
    /// Indexes into the listing of the sessions not watched yet, ascending.
    pub add: Vec<usize>,
}

/// Compares the instance identifiers watched (`have`) with the ones listed now. A session in both is left as it is: its
/// events stay registered and its process is not looked up again.
pub(super) fn plan<K: PartialEq>(have: &[K], now: &[K]) -> Plan {
    Plan {
        drop: (0..have.len())
            .filter(|&i| !now.contains(&have[i]))
            .collect(),
        add: (0..now.len())
            .filter(|&i| !have.contains(&now[i]))
            .collect(),
    }
}

/// The watched sessions to let go when the session `key` disconnected: its watch (ascending). The session behind it is
/// dead even if a new one is listed under the same key, so the next [`plan`] adds that one again.
pub(super) fn forget<K: PartialEq>(have: &[K], key: &K) -> Vec<usize> {
    (0..have.len()).filter(|&i| have[i] == *key).collect()
}

/// The listed sessions that have an instance identifier, each with it as its key. A session whose identifier cannot be
/// read has no stable name (its place in the listing shifts when another session comes or goes), so it is not watched:
/// `skipped` is called with it instead.
pub(super) fn keyed<T>(
    listing: Vec<(Option<String>, T)>,
    mut skipped: impl FnMut(&T),
) -> Vec<(String, T)> {
    listing
        .into_iter()
        .filter_map(|(id, item)| match id {
            Some(id) => Some((id, item)),
            None => {
                skipped(&item);
                None
            }
        })
        .collect()
}

/// The processes looked up, by pid and creation time: an app that opens and closes the microphone again and again is
/// one lookup, and a reused pid (another creation time) is looked up again.
#[derive(Debug, Default)]
pub(super) struct ProcessCache(HashMap<u32, (u64, Process)>);

impl ProcessCache {
    /// The most processes kept; at the limit the cache starts over (a handful of apps use the microphone).
    const MAX: usize = 32;

    /// The process `pid` created at `created`: the kept answer, else `lookup`'s (kept). `created` `None` (the process
    /// cannot be opened): `lookup` runs and nothing is kept, since a reused pid could not be told apart.
    pub(super) fn get(
        &mut self,
        pid: u32,
        created: Option<u64>,
        lookup: impl FnOnce(u32) -> Process,
    ) -> Process {
        let Some(created) = created else {
            return lookup(pid);
        };
        if let Some((at, process)) = self.0.get(&pid) {
            if *at == created {
                return process.clone();
            }
        }
        let process = lookup(pid);
        if self.0.len() >= Self::MAX {
            self.0.clear();
        }
        self.0.insert(pid, (created, process.clone()));
        process
    }
}

#[cfg(test)]
mod tests;
