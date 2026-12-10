//! The pure part of the mixer (`docs/audio-items.md` 6.1): the group key of a session, which sessions show, one row from
//! the sessions of a group, the order of the rows, and what a failed set call asks for. The worker reads the facts from
//! the system and calls these.

use super::{Row, RowKey};
use crate::audio::app::{combine, Process, Reading};

/// The group of the system sounds session.
pub const SYSTEM_GROUP: &str = "system";

/// `AudioSessionState` as the mixer needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SessionState {
    Active,
    Inactive,
    Expired,
}

impl SessionState {
    /// From `AudioSessionState` (0 inactive, 1 active, 2 expired); a value the system adds later counts as inactive.
    pub(super) fn from_raw(raw: i32) -> Self {
        match raw {
            1 => Self::Active,
            2 => Self::Expired,
            _ => Self::Inactive,
        }
    }
}

/// The group key of a session: `system` for the system sounds, else `aumid:<AUMID>`, else `path:<image path>`, else
/// `pid:<n>`. The AUMID and the path are lower case (both are case-insensitive for Windows), the path has one kind of
/// slash and no outer spaces. An empty AUMID or path is none. Several processes of one app share a key, so they are one
/// row.
pub(super) fn group_key(system: bool, process: &Process) -> String {
    if system {
        return SYSTEM_GROUP.to_string();
    }
    if let Some(aumid) = process
        .aumid
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty())
    {
        return format!("aumid:{}", aumid.to_lowercase());
    }
    if let Some(path) = process
        .image
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        return format!("path:{}", path.replace('/', "\\").to_lowercase());
    }
    format!("pid:{}", process.pid)
}

/// What decides whether a session shows.
pub(super) struct Candidate<'a> {
    /// The pid the session reports.
    pub pid: u32,
    pub state: SessionState,
    pub system: bool,
    /// The process facts (`process_of`): its image is `None` when the process cannot be opened.
    pub process: &'a Process,
}

/// The session shows: it is not expired, it is not ours, and its process is there. The system sounds session shows
/// whatever its pid says. An active session has a live process (it is streaming), so it shows even when the process
/// cannot be opened (a protected one, which then groups by pid); an inactive one shows only when its process answers
/// `OpenProcess`, which is what Windows' own mixer does.
pub(super) fn keep(c: &Candidate, own_pid: u32) -> bool {
    match (c.state, c.system) {
        (SessionState::Expired, _) => false,
        (_, true) => true,
        _ if c.pid == own_pid || c.process.pid == own_pid => false,
        (SessionState::Active, false) => true,
        (SessionState::Inactive, false) => c.process.image.is_some(),
    }
}

/// One session as the worker read it.
#[derive(Clone, Debug)]
pub(super) struct SessionFacts {
    pub device_id: String,
    pub group: String,
    pub system: bool,
    pub active: bool,
    pub process: Process,
    pub display_name: Option<String>,
    pub reading: Reading,
}

/// The rows of a read: one per `(device, group)`, in the order of the first session of each; then the active rows, then the
/// inactive ones, the system sounds last (the order of the first read, 6.3: the popover sorts by name inside).
pub(super) fn rows_of(facts: &[SessionFacts]) -> Vec<Row> {
    let mut groups: Vec<Vec<&SessionFacts>> = Vec::new();
    for f in facts {
        match groups
            .iter_mut()
            .find(|g| g[0].device_id == f.device_id && g[0].group == f.group)
        {
            Some(g) => g.push(f),
            None => groups.push(vec![f]),
        }
    }
    let mut rows: Vec<Row> = groups.iter().map(|g| row_of(g)).collect();
    rows.sort_by_key(|r| (r.system, !r.active));
    rows
}

/// The row of a non-empty group: the process facts of its first active session (else its first), the first display name
/// that is not empty, the loudest volume, muted only when every session is.
fn row_of(group: &[&SessionFacts]) -> Row {
    let lead = group.iter().find(|f| f.active).unwrap_or(&group[0]);
    let readings: Vec<Reading> = group.iter().map(|f| f.reading).collect();
    let level = combine(&readings).unwrap_or(lead.reading);
    Row {
        key: RowKey {
            device_id: lead.device_id.clone(),
            group: lead.group.clone(),
        },
        pid: lead.process.pid,
        image: lead.process.image.clone(),
        aumid: lead.process.aumid.clone(),
        display_name: group.iter().find_map(|f| f.display_name.clone()),
        system: lead.system,
        active: group.iter().any(|f| f.active),
        volume: level.volume,
        muted: level.muted,
    }
}

/// The ids to add and the ids to drop when the set of active endpoints goes from `old` to `new`.
pub(super) fn diff_ids(old: &[String], new: &[String]) -> (Vec<String>, Vec<String>) {
    let added = new.iter().filter(|n| !old.contains(n)).cloned().collect();
    let removed = old.iter().filter(|o| !new.contains(o)).cloned().collect();
    (added, removed)
}

/// What a failed set call asks the worker to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Recovery {
    /// The audio service is not there: build every object again.
    Rebuild,
    /// The device was invalidated (a stale session): scan its sessions again; the set is dropped.
    Rescan,
    Nothing,
}

/// `AUDCLNT_E_DEVICE_INVALIDATED`.
const DEVICE_INVALIDATED: u32 = 0x8889_0004;

pub(super) fn recovery(hr: i32) -> Recovery {
    if crate::audio::service::is_service_error(hr) {
        Recovery::Rebuild
    } else if hr as u32 == DEVICE_INVALIDATED {
        Recovery::Rescan
    } else {
        Recovery::Nothing
    }
}
