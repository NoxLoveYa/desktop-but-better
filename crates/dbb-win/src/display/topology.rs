//! The display mode (`docs/display-item.md` 6): reading it, `SDC_VALIDATE`, apply and revert, and the control worker that
//! runs them. Work package WP1.
//!
//! [`topology_of`] and the flag conversions are pure. [`validate`] only asks the system; [`apply`] and [`revert`] change
//! the screens, so they run on the control worker ([`start`], [`send`]), never on the UI thread and never in a test.

use windows::Win32::{
    Devices::Display::{
        GetDisplayConfigBufferSizes, QueryDisplayConfig, SetDisplayConfig, DISPLAYCONFIG_MODE_INFO,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED, DISPLAYCONFIG_PATH_INFO,
        DISPLAYCONFIG_TOPOLOGY_CLONE, DISPLAYCONFIG_TOPOLOGY_EXTEND,
        DISPLAYCONFIG_TOPOLOGY_EXTERNAL, DISPLAYCONFIG_TOPOLOGY_ID,
        DISPLAYCONFIG_TOPOLOGY_INTERNAL, QDC_DATABASE_CURRENT, QDC_ONLY_ACTIVE_PATHS,
        QDC_VIRTUAL_MODE_AWARE, QUERY_DISPLAY_CONFIG_FLAGS, SDC_ALLOW_CHANGES, SDC_APPLY,
        SDC_SAVE_TO_DATABASE, SDC_TOPOLOGY_CLONE, SDC_TOPOLOGY_EXTEND, SDC_TOPOLOGY_EXTERNAL,
        SDC_TOPOLOGY_INTERNAL, SDC_USE_SUPPLIED_DISPLAY_CONFIG, SDC_VALIDATE,
        SDC_VIRTUAL_MODE_AWARE, SET_DISPLAY_CONFIG_FLAGS,
    },
    Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS},
};

use super::Topology;

mod panel;
mod worker;

pub use panel::panel_shared;
pub use worker::{send, start, stop, take, Outcome};

/// A Win32 error code of a CCD call (`ERROR_BAD_CONFIGURATION` 1610, `ERROR_GEN_FAILURE` 31, `ERROR_INVALID_PARAMETER` 87,
/// `ERROR_ACCESS_DENIED` 5 in a remote session, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Win32Error(pub u32);

impl std::fmt::Display for Win32Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "error {}", self.0)
    }
}

/// The four modes in the order of the popover's rows (`docs/display-item.md` 6.1).
pub const MODES: [Topology; 4] = [
    Topology::Internal,
    Topology::Clone,
    Topology::Extend,
    Topology::External,
];

/// The `SDC_TOPOLOGY_*` flag of a mode.
pub fn flag(mode: Topology) -> SET_DISPLAY_CONFIG_FLAGS {
    match mode {
        Topology::Internal => SDC_TOPOLOGY_INTERNAL,
        Topology::Clone => SDC_TOPOLOGY_CLONE,
        Topology::Extend => SDC_TOPOLOGY_EXTEND,
        Topology::External => SDC_TOPOLOGY_EXTERNAL,
    }
}

/// The mode of one `SDC_TOPOLOGY_*` flag; `None` for anything else (and for a combination).
#[cfg(test)]
fn from_flag(flag: SET_DISPLAY_CONFIG_FLAGS) -> Option<Topology> {
    MODES.into_iter().find(|&m| self::flag(m) == flag)
}

/// The mode of a `DISPLAYCONFIG_TOPOLOGY_ID` (1, 2, 4, 8); `None` for any other value.
pub fn from_database_id(id: i32) -> Option<Topology> {
    match DISPLAYCONFIG_TOPOLOGY_ID(id) {
        DISPLAYCONFIG_TOPOLOGY_INTERNAL => Some(Topology::Internal),
        DISPLAYCONFIG_TOPOLOGY_CLONE => Some(Topology::Clone),
        DISPLAYCONFIG_TOPOLOGY_EXTEND => Some(Topology::Extend),
        DISPLAYCONFIG_TOPOLOGY_EXTERNAL => Some(Topology::External),
        _ => None,
    }
}

/// `true` for a laptop panel: the output technology says internal, or an embedded panel link (eDP, UDI) or LVDS.
pub fn is_internal(output_technology: i32) -> bool {
    [
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS,
    ]
    .iter()
    .any(|t| t.0 == output_technology)
}

/// What [`topology_of`] needs of one active path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PathFact {
    /// The source of the path: its adapter (`LowPart`, `HighPart`) and its id. Paths that share one are a clone.
    pub source: (u32, i32, u32),
    /// The target is a laptop panel.
    pub internal: bool,
}

/// The current mode from the active paths (`docs/display-item.md` 6.2). Several paths on one source: Duplicate;
/// several sources: Extend; one path: its target says PC screen only (internal) or Second screen only. An external
/// target alone is also what a desktop shows when the system keeps one of two monitors on (which one counts as "PC
/// screen" is the system's choice): `database` is then the mode of the system's display database
/// (`QDC_DATABASE_CURRENT`), and `Internal` there decides for "PC screen only". `None` for no path.
pub fn topology_of(paths: &[PathFact], database: Option<Topology>) -> Option<Topology> {
    let first = paths.first()?;
    let shared = paths
        .iter()
        .enumerate()
        .any(|(i, p)| paths[..i].iter().any(|q| q.source == p.source));
    if shared {
        Some(Topology::Clone)
    } else if paths.len() > 1 {
        Some(Topology::Extend)
    } else if first.internal || database == Some(Topology::Internal) {
        Some(Topology::Internal)
    } else {
        Some(Topology::External)
    }
}

/// Which modes `SDC_VALIDATE` accepts (`docs/display-item.md` 6.1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modes {
    pub internal: bool,
    pub clone: bool,
    pub extend: bool,
    pub external: bool,
}

impl Modes {
    pub fn get(&self, mode: Topology) -> bool {
        match mode {
            Topology::Internal => self.internal,
            Topology::Clone => self.clone,
            Topology::Extend => self.extend,
            Topology::External => self.external,
        }
    }

    pub fn set(&mut self, mode: Topology, valid: bool) {
        match mode {
            Topology::Internal => self.internal = valid,
            Topology::Clone => self.clone = valid,
            Topology::Extend => self.extend = valid,
            Topology::External => self.external = valid,
        }
    }

    /// How many modes validate: the mode block is shown for two or more.
    pub fn count(&self) -> usize {
        MODES.into_iter().filter(|&m| self.get(m)).count()
    }
}

/// The active configuration as it was just before [`apply`], and the mode it had: what [`revert`] puts back.
#[derive(Clone)]
pub struct Saved {
    paths: Vec<DISPLAYCONFIG_PATH_INFO>,
    modes: Vec<DISPLAYCONFIG_MODE_INFO>,
    /// The mode before the change; `None` when it could not be told.
    pub old: Option<Topology>,
}

/// The active paths and modes, and the database's topology id when `database` (`QDC_DATABASE_CURRENT` has no mode
/// flags of its own).
fn query(
    flags: QUERY_DISPLAY_CONFIG_FLAGS,
    database: bool,
) -> Result<
    (
        Vec<DISPLAYCONFIG_PATH_INFO>,
        Vec<DISPLAYCONFIG_MODE_INFO>,
        i32,
    ),
    Win32Error,
> {
    // The tables can grow between the size call and the read (a monitor plugged in): ask again.
    for _ in 0..4 {
        let (mut path_count, mut mode_count) = (0u32, 0u32);
        // SAFETY: plain calls; the pointers are live locals and the arrays have the counts the system asked for.
        let rc = unsafe { GetDisplayConfigBufferSizes(flags, &mut path_count, &mut mode_count) };
        if rc != ERROR_SUCCESS {
            return Err(Win32Error(rc.0));
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        let mut id = DISPLAYCONFIG_TOPOLOGY_ID(0);
        // SAFETY: as above.
        let rc = unsafe {
            QueryDisplayConfig(
                flags,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                database.then_some(&mut id as *mut _),
            )
        };
        if rc == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if rc != ERROR_SUCCESS {
            return Err(Win32Error(rc.0));
        }
        paths.truncate(path_count as usize);
        modes.truncate(mode_count as usize);
        return Ok((paths, modes, id.0));
    }
    Err(Win32Error(ERROR_INSUFFICIENT_BUFFER.0))
}

/// The active paths and modes (`QDC_ONLY_ACTIVE_PATHS | QDC_VIRTUAL_MODE_AWARE`).
pub(super) fn query_active(
) -> Result<(Vec<DISPLAYCONFIG_PATH_INFO>, Vec<DISPLAYCONFIG_MODE_INFO>), Win32Error> {
    query(QDC_ONLY_ACTIVE_PATHS | QDC_VIRTUAL_MODE_AWARE, false).map(|(p, m, _)| (p, m))
}

/// The mode of the system's display database, `None` when it cannot be read.
fn database_mode() -> Option<Topology> {
    let (_, _, id) = query(QDC_DATABASE_CURRENT, true).ok()?;
    from_database_id(id)
}

/// What [`topology_of`] reads of the paths.
pub(super) fn facts(paths: &[DISPLAYCONFIG_PATH_INFO]) -> Vec<PathFact> {
    paths
        .iter()
        .map(|p| PathFact {
            source: (
                p.sourceInfo.adapterId.LowPart,
                p.sourceInfo.adapterId.HighPart,
                p.sourceInfo.id,
            ),
            internal: is_internal(p.targetInfo.outputTechnology.0),
        })
        .collect()
}

/// The current mode of the active `paths`; the database is read only for the one case that needs it (one external
/// path).
pub(super) fn current(paths: &[DISPLAYCONFIG_PATH_INFO]) -> Option<Topology> {
    let facts = facts(paths);
    let tie = facts.len() == 1 && !facts[0].internal;
    topology_of(&facts, if tie { database_mode() } else { None })
}

/// `true` when the system accepts the mode (`SDC_VALIDATE | flag`); nothing changes. A remote session, an error or a
/// refusal is `false`.
pub fn validate(mode: Topology) -> bool {
    // SAFETY: a plain call with no arrays; `SDC_VALIDATE` changes nothing.
    unsafe { SetDisplayConfig(None, None, SDC_VALIDATE | flag(mode)) == ERROR_SUCCESS.0 as i32 }
}

/// [`validate`] for the four modes.
pub fn validate_all() -> Modes {
    let mut modes = Modes::default();
    for mode in MODES {
        modes.set(mode, validate(mode));
    }
    modes
}

/// Applies a mode, as Win+P does (`SDC_APPLY | flag`: the last configuration of that kind from the display
/// database). Saves the active configuration and the old mode first. Takes seconds and changes the screens: the
/// control worker calls it, never the UI thread.
pub fn apply(mode: Topology) -> Result<Saved, Win32Error> {
    let (paths, modes) = query_active()?;
    let saved = Saved {
        old: current(&paths),
        paths,
        modes,
    };
    // SAFETY: a plain call with no arrays.
    let rc = unsafe { SetDisplayConfig(None, None, SDC_APPLY | flag(mode)) };
    if rc == ERROR_SUCCESS.0 as i32 {
        Ok(saved)
    } else {
        Err(Win32Error(rc as u32))
    }
}

/// Puts back what [`apply`] saved: the saved paths and modes; when that fails (a monitor left meanwhile) the old mode
/// by its flag; when that fails too the error of the first try (the caller logs it, Win+P remains).
pub fn revert(saved: &Saved) -> Result<(), Win32Error> {
    let flags = SDC_APPLY
        | SDC_USE_SUPPLIED_DISPLAY_CONFIG
        | SDC_SAVE_TO_DATABASE
        | SDC_ALLOW_CHANGES
        | SDC_VIRTUAL_MODE_AWARE;
    // SAFETY: the slices are live for the call and hold what `QueryDisplayConfig` returned.
    let rc = unsafe { SetDisplayConfig(Some(&saved.paths), Some(&saved.modes), flags) };
    if rc == ERROR_SUCCESS.0 as i32 {
        return Ok(());
    }
    log::warn!("display: restoring the saved configuration failed: error {rc}");
    let Some(old) = saved.old else {
        return Err(Win32Error(rc as u32));
    };
    // SAFETY: a plain call with no arrays.
    let again = unsafe { SetDisplayConfig(None, None, SDC_APPLY | flag(old)) };
    if again == ERROR_SUCCESS.0 as i32 {
        Ok(())
    } else {
        log::warn!("display: restoring the old mode {old:?} failed: error {again}");
        Err(Win32Error(rc as u32))
    }
}

#[cfg(test)]
mod tests;
