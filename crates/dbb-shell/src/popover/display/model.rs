//! What the display popover shows, as data (`docs/display-item.md` 4.4, 5.1, 6.1, 9, 11): one [`Row`] per display, the
//! mode block and the lines under it. Pure: the popover builds a [`Model`] from the snapshot and what the layers report,
//! the layout and the painting read it.

use dbb_win::display::{
    topology::{Modes, Win32Error, MODES},
    Brightness, Display as Monitor, Hdr, Snapshot, TargetId, Topology,
};

use crate::display::ModeFailure;

/// More displays than this are left out (the popover would not fit a small screen).
pub const MAX_DISPLAYS: usize = 4;

pub const CHECKING: &str = "Checking…";
pub const NO_ANSWER: &str = "No answer";
pub const UNSUPPORTED_LINE: &str = "Brightness: use the monitor's buttons";
pub const MODE_HEADER: &str = "Mode";
pub const PENDING_LINE: &str = "Keep or revert the last change first";
pub const REMOTE_LINE: &str = "Display controls are not available in a remote session";
pub const NONE_LINE: &str = "No display information";
pub const HDR_LABEL: &str = "HDR";
pub const MAIN_LABEL: &str = "Main";
pub const NOTE_FAILED: &str = "Could not switch HDR";
pub const NOTE_LIMITED: &str = "HDR is limited by power settings";
pub const NOTE_INACTIVE: &str = "Not active";
/// The level a slider shows before anything is known.
pub const DEFAULT_PERCENT: u8 = 50;

/// The HDR pill of a display (`None`: HDR is not supported there, no pill).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pill {
    Off,
    On,
    /// A write is in flight: the state it is going to, dimmed, not clickable.
    Switching {
        on: bool,
    },
    /// Limited by policy (a laptop on battery): dimmed, not clickable.
    Limited,
}

impl Pill {
    /// A click flips it.
    pub fn clickable(self) -> bool {
        matches!(self, Pill::Off | Pill::On)
    }
}

/// The brightness row of a display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slider {
    /// A slider the user can move.
    Level(u8),
    /// A dimmed slider at `percent` that cannot be moved, with `label` in place of the percent.
    Busy { percent: u8, label: &'static str },
    /// No slider: the dim line of 4.4.
    Unsupported,
}

impl Slider {
    pub fn has_track(self) -> bool {
        !matches!(self, Slider::Unsupported)
    }

    pub fn percent(self) -> Option<u8> {
        match self {
            Slider::Level(p) | Slider::Busy { percent: p, .. } => Some(p),
            Slider::Unsupported => None,
        }
    }
}

/// One display of the popover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub target: TargetId,
    pub name: String,
    pub main: bool,
    pub pill: Option<Pill>,
    pub slider: Slider,
    /// The one line under the display: a failure, the policy limit, or "Not active".
    pub note: Option<&'static str>,
}

/// One radio row of the mode block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModeRow {
    pub mode: Topology,
    pub label: &'static str,
    pub current: bool,
    /// The system accepts it (`SDC_VALIDATE`) and no revert is pending.
    pub enabled: bool,
}

/// Everything the popover shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Model {
    /// The one line under the title when there is nothing else to show (a remote session, no displays).
    pub intro: Option<&'static str>,
    pub displays: Vec<Row>,
    /// Empty when the block is hidden (fewer than two modes validate).
    pub modes: Vec<ModeRow>,
    /// Under the mode rows: the pending-revert line, or the failure of the last switch.
    pub mode_line: Option<String>,
}

/// What [`Model::build`] needs besides the snapshot; each `Vec` is parallel to `snapshot.displays`.
pub struct Inputs<'a> {
    pub brightness: &'a [Brightness],
    /// The level the user put on the slider (kept when the monitor stops answering).
    pub shown: &'a [Option<u8>],
    pub switching: &'a [bool],
    pub hdr_failed: &'a [TargetId],
    pub modes: Option<Modes>,
    pub revert_pending: bool,
    pub mode_error: Option<(ModeFailure, Win32Error)>,
}

/// The row label of a mode (Windows' Win+P names).
pub fn mode_label(mode: Topology) -> &'static str {
    match mode {
        Topology::Internal => "PC screen only",
        Topology::Clone => "Duplicate",
        Topology::Extend => "Extend",
        Topology::External => "Second screen only",
    }
}

/// "Windows could not switch to Extend (error 1610)", or "Windows could not restore the previous display mode (error
/// 1610)".
pub fn mode_error_text(failure: ModeFailure, error: Win32Error) -> String {
    match failure {
        ModeFailure::Switch(mode) => {
            format!("Windows could not switch to {} ({error})", mode_label(mode))
        }
        ModeFailure::Revert => {
            format!("Windows could not restore the previous display mode ({error})")
        }
    }
}

/// The pill of `hdr` while a write is (`switching`) or is not in flight.
pub fn pill_of(hdr: Hdr, switching: bool) -> Option<Pill> {
    match (hdr, switching) {
        (Hdr::Unsupported, _) => None,
        (Hdr::Limited, _) => Some(Pill::Limited),
        (Hdr::On { .. }, true) => Some(Pill::Switching { on: false }),
        (Hdr::Off, true) => Some(Pill::Switching { on: true }),
        (Hdr::On { .. }, false) => Some(Pill::On),
        (Hdr::Off, false) => Some(Pill::Off),
    }
}

/// The line under a display (5.1, 9): a failed write first, then the limit, then "Not active" (HDR on, display not in
/// HDR yet). Nothing while a write is in flight.
pub fn hdr_note(hdr: Hdr, switching: bool, failed: bool) -> Option<&'static str> {
    if failed {
        return Some(NOTE_FAILED);
    }
    match hdr {
        _ if switching => None,
        Hdr::Limited => Some(NOTE_LIMITED),
        Hdr::On { active: false } => Some(NOTE_INACTIVE),
        _ => None,
    }
}

/// The brightness state with the session's cached level filled in: a monitor with no worker, or one still probing, opens
/// with the last level it had (4.3, "stale while revalidate").
pub fn merge(state: Option<Brightness>, cached: Option<u8>) -> Brightness {
    match state {
        None | Some(Brightness::Checking { .. }) => Brightness::Checking { cached },
        Some(other) => other,
    }
}

/// The slider row of a brightness state (4.4); `shown`: the level the user put there.
pub fn slider_of(state: Brightness, shown: Option<u8>) -> Slider {
    match state {
        Brightness::Level { percent } => Slider::Level(percent.min(100)),
        Brightness::Checking { cached } => Slider::Busy {
            percent: cached.or(shown).unwrap_or(DEFAULT_PERCENT),
            label: CHECKING,
        },
        Brightness::NotResponding => Slider::Busy {
            percent: shown.unwrap_or(DEFAULT_PERCENT),
            label: NO_ANSWER,
        },
        Brightness::Unsupported => Slider::Unsupported,
    }
}

/// The four mode rows (6.1) when at least two modes validate, else none.
pub fn mode_rows(current: Option<Topology>, valid: Modes, pending: bool) -> Vec<ModeRow> {
    if valid.count() < 2 {
        return Vec::new();
    }
    MODES
        .into_iter()
        .map(|mode| ModeRow {
            mode,
            label: mode_label(mode),
            current: current == Some(mode),
            enabled: valid.get(mode) && !pending,
        })
        .collect()
}

/// The bar's own monitor first (the order of the rest stays), as 7.2 asks. `bar`: its `HMONITOR`.
pub fn bar_first(displays: &mut [Monitor], bar: Option<isize>) {
    if let Some(bar) = bar.filter(|b| *b != 0) {
        displays.sort_by_key(|d| d.monitor != bar);
    }
}

impl Model {
    pub fn build(snap: &Snapshot, inputs: &Inputs<'_>) -> Self {
        if snap.remote || snap.displays.is_empty() {
            return Self {
                intro: Some(if snap.remote { REMOTE_LINE } else { NONE_LINE }),
                ..Self::default()
            };
        }
        let at = |i: usize| {
            (
                inputs.shown.get(i).copied().flatten(),
                inputs.switching.get(i),
            )
        };
        let displays = snap
            .displays
            .iter()
            .take(MAX_DISPLAYS)
            .enumerate()
            .map(|(i, d)| {
                let (shown, switching) = at(i);
                let switching = switching.copied().unwrap_or(false);
                let state = inputs
                    .brightness
                    .get(i)
                    .copied()
                    .unwrap_or(Brightness::Checking { cached: None });
                let failed = inputs.hdr_failed.contains(&d.target);
                Row {
                    target: d.target,
                    name: d.name.clone(),
                    main: d.primary,
                    pill: pill_of(d.hdr, switching),
                    slider: slider_of(state, shown),
                    note: hdr_note(d.hdr, switching, failed),
                }
            })
            .collect();
        let modes = inputs
            .modes
            .map(|m| mode_rows(snap.topology, m, inputs.revert_pending))
            .unwrap_or_default();
        let mode_line = if modes.is_empty() {
            None
        } else if inputs.revert_pending {
            Some(PENDING_LINE.to_string())
        } else {
            inputs.mode_error.map(|(m, e)| mode_error_text(m, e))
        };
        Self {
            intro: None,
            displays,
            modes,
            mode_line,
        }
    }
}

#[cfg(test)]
mod tests;
