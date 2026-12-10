//! The display controls for the top bar's display item (`docs/display-item.md`): which displays are active and how they
//! are joined (the display mode), whether HDR is on, and the brightness of each monitor. Documented APIs only: the CCD
//! functions (`QueryDisplayConfig`, `SetDisplayConfig`, `DisplayConfigGetDeviceInfo`), the Monitor Configuration API
//! (DDC/CI), WMI for a laptop panel, and `Windows.Graphics.Display` for "HDR changed elsewhere".
//!
//! This module is the contract the work packages share: the data types of §7.1 and the jobs the workers take. The
//! parts are:
//!
//! * [`snapshot`] (WP1): the snapshot at popover open and the shown names.
//! * [`topology`] (WP1): the display mode (read, validate, apply, revert) and the control worker.
//! * [`hdr`] (WP1): the HDR read and write.
//! * [`ddc`] (WP2): one DDC/CI worker per `HMONITOR`.
//! * [`wmi`] (WP3): the laptop panel's brightness through WMI.
//! * [`colour`] (WP7a): the `DisplayInformation` subscription, so an HDR change made elsewhere is seen.
//!
//! # No polling
//!
//! Nothing here runs while the popover is closed and no revert is pending. The workers follow `dbb_win::network`: a
//! `Job` channel, a generation counter (`stop` never waits, so a hung I²C or mode-set call can neither block the UI nor
//! publish late), state behind a mutex, and a [`Notify`] that only posts a message to the UI thread.

pub mod colour;
pub mod ddc;
pub mod hdr;
pub mod snapshot;
pub mod topology;
pub mod wmi;

use std::sync::Arc;

/// The function a worker calls, from its own thread, after it changed the state the UI reads (a DDC or WMI read or
/// write, a topology or HDR result). It posts `WM_APP_DISPLAY` and does nothing else, so keep it short. The `start`
/// functions of the workers take it as `impl Fn() + Send + Sync + 'static`; workers that share one (one DDC worker per
/// monitor) share the `Arc`.
pub type Notify = Arc<dyn Fn() + Send + Sync + 'static>;

/// A display target: the LUID of its adapter (`LowPart`, `HighPart`: a `u32` and an `i32`) and the target id. The key
/// of the HDR calls and of the display's place in a `QueryDisplayConfig` path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TargetId {
    /// `LUID.HighPart`, `LUID.LowPart`.
    pub adapter: (u32, i32),
    pub id: u32,
}

/// One active display (one `DISPLAYCONFIG_PATH_INFO`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Display {
    pub target: TargetId,
    /// The GDI name of its source, `\\.\DISPLAY1`: the key that joins `MONITORINFOEXW.szDevice` and the bars.
    pub device: String,
    /// The `HMONITOR` of the source, 0 when it has none.
    pub monitor: isize,
    /// The shown name (see `snapshot::names`).
    pub name: String,
    /// `monitorDevicePath`: the key of the per-session brightness cache.
    pub path: String,
    pub internal: bool,
    pub primary: bool,
    pub hdr: Hdr,
}

/// The HDR state of a display (`docs/display-item.md` 5.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hdr {
    /// The display or the driver cannot do HDR: no toggle.
    Unsupported,
    Off,
    /// The user switched HDR on; `active` is whether the display is in HDR mode now ("Not active" when it is not).
    On {
        active: bool,
    },
    /// HDR is supported but limited by policy (a laptop on battery or in energy saver): the toggle is disabled.
    Limited,
}

/// The display mode (Win+P). `SDC_TOPOLOGY_INTERNAL`, `_CLONE`, `_EXTEND`, `_EXTERNAL`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Topology {
    /// PC screen only.
    Internal,
    /// Duplicate.
    Clone,
    Extend,
    /// Second screen only.
    External,
}

/// What the popover reads when it opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// The active displays, the bar's own monitor first (the caller orders them).
    pub displays: Vec<Display>,
    /// The current mode, `None` when it cannot be told.
    pub topology: Option<Topology>,
    /// A remote session (`SM_REMOTESESSION`, or `QueryDisplayConfig` refused): no display controls.
    pub remote: bool,
}

/// The brightness of one monitor as a row shows it (`docs/display-item.md` 4.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Brightness {
    /// Not read yet; `cached` is the last value of this session for this monitor.
    Checking { cached: Option<u8> },
    /// 0 to 100.
    Level { percent: u8 },
    /// The monitor does not answer a brightness read (DDC/CI off, or no WMI instance): no slider.
    Unsupported,
    /// Writes failed three times, or a call hangs: "No answer".
    NotResponding,
}

/// What a worker is asked to do. The UI sends jobs; it never makes the call itself.
///
/// The control worker (MTA) takes `Validate`, `Topology`, `Revert`, `Keep`, `Hdr` and, for the laptop panel, `Read`,
/// `Write` and `Watch`. A DDC worker (one per `HMONITOR`) takes `Read` and `Write`. Every worker takes `Stop`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    /// Try `SDC_VALIDATE` for the four modes; the result says which rows are enabled.
    Validate,
    /// Apply a mode. The worker keeps the configuration it saved just before the call, for `Revert`.
    Topology(Topology),
    /// Put back the configuration that `Topology` saved (then the old mode, when that fails).
    Revert,
    /// The user kept the new mode: forget the configuration `Topology` saved. No outcome.
    Keep,
    /// Switch HDR of a display.
    Hdr { target: TargetId, on: bool },
    /// Read the brightness (the first job of a DDC worker is the probe).
    Read,
    /// Send the percent waiting in the mailbox (the sender puts it there first, and sends this only when the mailbox
    /// was empty: the latest value wins).
    Write,
    /// The popover opened (`true`) or closed (`false`): start or cancel the WMI brightness event query.
    Watch(bool),
    /// Leave. Not waited for.
    Stop,
}
