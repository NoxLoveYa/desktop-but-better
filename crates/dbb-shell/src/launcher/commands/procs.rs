//! The kill mode's data (`docs/launcher-extras.md` §3.3): the process listing the worker read, the tracked windows each
//! process owns (name and count, from the window model), and the join of both into the programs the rows show.

use std::collections::HashMap;
use std::sync::Arc;

use dbb_launcher::catalog::ProcItem;
use dbb_launcher::intent::ProcRef;
use dbb_launcher::procs::{group, RawProc};
use dbb_win::process::ProcInfo;

use crate::apps::SwitchEntry;
use crate::launcher::windows::WinEnv;

/// What the window model knows of one process.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Owned {
    /// The display name of the app of its first window.
    name: String,
    /// Its tracked top-level windows.
    windows: Vec<i64>,
}

/// The tracked windows by the process that owns them. A packaged app's frame counts for its content process.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Owners {
    by_pid: HashMap<u32, Owned>,
}

impl Owners {
    /// The owners of the model's windows (`switch_list`), reading names and processes through `env`.
    pub(crate) fn collect(entries: &[SwitchEntry], env: &mut dyn WinEnv) -> Self {
        let mut by_pid: HashMap<u32, Owned> = HashMap::new();
        for e in entries {
            let name = env.app_name(&e.app, e.hwnd);
            for pid in env.pids(e.hwnd) {
                by_pid
                    .entry(pid)
                    .or_insert_with(|| Owned {
                        name: name.clone(),
                        windows: Vec::new(),
                    })
                    .windows
                    .push(e.hwnd as i64);
            }
        }
        Self { by_pid }
    }

    fn windows_of(&self, pid: u32) -> &[i64] {
        self.by_pid.get(&pid).map_or(&[], |o| o.windows.as_slice())
    }
}

/// The file name without `.exe`.
fn stem(image: &str) -> &str {
    let cut = image.len().saturating_sub(4);
    match image.get(cut..) {
        Some(ext) if ext.eq_ignore_ascii_case(".exe") => &image[..cut],
        _ => image,
    }
}

/// The processes with the name and the window count the model gives them (§3.3.1): the app's display name when the
/// process has a tracked window, else the file's description, else the file name without `.exe`.
pub(in crate::launcher) fn join(infos: &[ProcInfo], owners: &Owners) -> Vec<RawProc> {
    infos
        .iter()
        .map(|p| {
            let named = owners.by_pid.get(&p.pid).map(|o| o.name.clone());
            let described = p.description.clone().filter(|d| !d.trim().is_empty());
            RawProc {
                pid: p.pid,
                created: p.created,
                name: named
                    .or(described)
                    .unwrap_or_else(|| stem(&p.image).to_owned()),
                image: p.image.clone(),
                path: p.path.clone(),
                memory: p.memory,
                windows: owners.windows_of(p.pid).len(),
                elevated: p.elevated,
            }
        })
        .collect()
}

/// What went wrong with the kill mode; the session shows it as a note on the row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The listing could not be read.
    Read,
    /// Windows refused to end the program of row `key`.
    Refused { key: String, name: String },
}

impl Failure {
    /// The row key for `Session::end_failed`: the program's; empty for the whole list (no row has it).
    pub(crate) fn key(&self) -> &str {
        match self {
            Failure::Read => "",
            Failure::Refused { key, .. } => key,
        }
    }

    /// The note's text (§8).
    pub(crate) fn text(&self) -> String {
        match self {
            Failure::Read => "Could not read the running programs.".to_owned(),
            Failure::Refused { name, .. } => format!("Windows refused to end {name}."),
        }
    }
}

/// The kill mode's state: the newest listing, who owns which window, and the token of the newest read.
#[derive(Default)]
pub(in crate::launcher) struct Procs {
    token: u64,
    list: Option<Arc<Vec<ProcInfo>>>,
    owners: Owners,
}

impl Procs {
    /// A read (or an end that reads again) is about to start: its token. Older answers become stale.
    pub(in crate::launcher) fn begin(&mut self) -> u64 {
        self.token += 1;
        self.token
    }

    /// Whether `token` belongs to the newest read.
    pub(in crate::launcher) fn is_current(&self, token: u64) -> bool {
        token == self.token
    }

    /// The answer of the read `token`. Whether it replaced the listing (a stale one is dropped).
    pub(in crate::launcher) fn answered(&mut self, token: u64, list: Vec<ProcInfo>) -> bool {
        if !self.is_current(token) {
            return false;
        }
        self.list = Some(Arc::new(list));
        true
    }

    /// The panel closed or the commands went off: nothing stays, and an answer on its way is stale.
    pub(in crate::launcher) fn clear(&mut self) {
        self.token += 1;
        self.list = None;
        self.owners = Owners::default();
    }

    pub(in crate::launcher) fn set_owners(&mut self, owners: Owners) {
        self.owners = owners;
    }

    /// The session entered the kill mode and dropped its list: the listing goes too, so the rows that come are the
    /// answer of the read about to start (it makes every older answer stale itself).
    pub(in crate::launcher) fn forget_list(&mut self) {
        self.list = None;
        self.owners = Owners::default();
    }

    /// A listing is held (the owners are needed to name its programs).
    pub(in crate::launcher) fn listed(&self) -> bool {
        self.list.is_some()
    }

    /// The programs of the newest listing; `None` before one came.
    pub(in crate::launcher) fn items(&self) -> Option<Vec<ProcItem>> {
        let list = self.list.as_deref()?;
        Some(group(&join(list, &self.owners)))
    }

    /// The tracked windows of the processes `refs`, each once: what a first Enter asks to close (§3.3.3). Only a process
    /// of the newest listing with the same pid **and creation time** counts: a reused pid owns windows the user was
    /// never shown.
    pub(in crate::launcher) fn windows_of(&self, refs: &[ProcRef]) -> Vec<i64> {
        let Some(list) = self.list.as_deref() else {
            return Vec::new();
        };
        let mut out: Vec<i64> = Vec::new();
        for r in refs.iter().filter(|r| {
            list.iter()
                .any(|p| p.pid == r.pid && p.created == r.created)
        }) {
            for h in self.owners.windows_of(r.pid) {
                if !out.contains(h) {
                    out.push(*h);
                }
            }
        }
        out
    }

    /// The processes of `refs` the newest listing holds as elevated, with the same creation time: all an elevated end
    /// may name (`taskkill` cannot check the creation time itself, and a UAC prompt must never approve a pid the user
    /// was not shown).
    pub(in crate::launcher) fn elevated_in_list(&self, refs: &[ProcRef]) -> Vec<ProcRef> {
        let Some(list) = self.list.as_deref() else {
            return Vec::new();
        };
        refs.iter()
            .filter(|r| {
                list.iter().any(|p| {
                    p.pid == r.pid
                        && p.created == r.created
                        && p.elevated
                        && !dbb_win::process::is_denied(&p.image)
                })
            })
            .copied()
            .collect()
    }

    /// The failures of an end that Windows refused for `refused`: one per program, named from the listing the end acted
    /// on. One `info` line names the image files only.
    pub(in crate::launcher) fn refused(&self, refused: &[ProcRef]) -> Vec<Failure> {
        let Some(list) = self.list.as_deref() else {
            return Vec::new();
        };
        let items = group(&join(list, &self.owners));
        let mut out: Vec<Failure> = Vec::new();
        for r in refused {
            let Some(item) = items.iter().find(|i| i.procs.contains(r)) else {
                continue;
            };
            log::info!("launcher: Windows refused to end {}", item.image);
            let failure = Failure::Refused {
                key: item.key.clone(),
                name: item.name.clone(),
            };
            if !out.contains(&failure) {
                out.push(failure);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;
