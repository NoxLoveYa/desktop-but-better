//! The interface between the harness and a live backdrop source.
//!
//! A source delivers the pixels behind the glass: the `Region` of the virtual desktop that
//! `layout::layout` computed (glass + draw margin + blur reach), as BGRA. The harness owns
//! the glass window, the stage, the frame watcher and every test; a new source (LB1 host
//! backdrop mirror, LB2 thumbnail mirror, LB3 per-window capture) only implements
//! [`BackdropSource`] and gets one line in [`create`].
//!
//! Threading: the harness creates, starts, polls and stops a source on its UI thread (the
//! winit thread, the same thread as the glass window; a Windows.UI.Composition dispatcher
//! queue can be made there). A source may run its own threads and wakes the UI thread
//! through [`Wake`] when a frame is waiting in `take`.
//!
//! Rules every source follows (the harness checks them, see the README):
//!
//! * No display affinity on any window it creates, and every window it creates is
//!   registered in `ctx.registry` (acceptance check A1).
//! * Event-driven: no frame without a reason, no polling loop.
//! * The frame never contains our own glass (A6, purity).

use std::{
    path::PathBuf,
    str::FromStr,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

use crate::{
    layout::Region,
    sys::{affinity::Registry, win::MonitorInfo},
};

/// How a mirror source hides its own window (LB1 and LB2; the harness only passes it on,
/// the snapshot and the control ignore it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HideMode {
    /// `DWMWA_CLOAK`: still composed by DWM, not shown.
    Cloak,
    /// Uncloaked, directly under the glass, click-through.
    Under,
    /// Moved off every monitor.
    Offscreen,
    /// Uncloaked but a layered window at 1/255 opacity (LB1 trick: does DWM draw the
    /// host backdrop into a capture of a window it hardly shows?).
    Alpha,
}

impl FromStr for HideMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "cloak" => Ok(Self::Cloak),
            "under" => Ok(Self::Under),
            "offscreen" => Ok(Self::Offscreen),
            "alpha" => Ok(Self::Alpha),
            _ => Err(format!(
                "--hide wants cloak, under, offscreen or alpha, not {s}"
            )),
        }
    }
}

/// Whether and how the LB1 mirror dirties its own window (`--poke`). A window capture only
/// delivers a frame when the window's own composition changed; LB1 found that a changing
/// backdrop behind a host-backdrop window does not count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PokeMode {
    /// The design as written: no poke, frames only when DWM makes them.
    None,
    /// One change 400 ms after start (does a later frame carry the backdrop?).
    Once,
    /// A Composition animation changes one pixel on every DWM frame (the capture then
    /// delivers a frame per DWM frame).
    Every,
}

impl FromStr for PokeMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "none" => Ok(Self::None),
            "once" => Ok(Self::Once),
            "every" => Ok(Self::Every),
            _ => Err(format!("--poke wants none, once or every, not {s}")),
        }
    }
}

/// Wakes the harness's UI thread: "a frame is waiting in `take`". Cheap, callable from any
/// thread, coalesced by the harness.
#[derive(Clone)]
pub struct Wake(Arc<dyn Fn() + Send + Sync>);

impl Wake {
    pub fn new(f: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }

    pub fn call(&self) {
        (self.0)();
    }
}

/// What the harness gives a source at `start`. The snapshot and the control read only the
/// monitor and the wake-up; `glass_hwnd`, `hide` and `registry` are for the mirrors (LB1+).
#[allow(dead_code)]
pub struct SourceContext {
    /// The monitor the glass is on.
    pub monitor: MonitorInfo,
    /// The glass window (`HWND` as an integer): a mirror stacks itself under it.
    pub glass_hwnd: isize,
    pub hide: HideMode,
    pub poke: PokeMode,
    /// Register every window the source creates, for the A1 check.
    pub registry: Registry,
    pub wake: Wake,
    /// The `--out` directory: a source may drop diagnostic pictures there.
    pub out: PathBuf,
}

/// One delivered backdrop: `region` of the virtual desktop, BGRA, tightly packed
/// (`region.w * region.h * 4` bytes). Pixels outside the monitor repeat its edge.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct BackdropFrame {
    pub region: Region,
    pub bgra: Vec<u8>,
    /// When the OS composed the frame, in `win::qpc_100ns` units; 0 when the source cannot
    /// tell (a snapshot).
    pub captured_at: i64,
    /// Counts the frames of this source, from 1.
    pub seq: u64,
}

impl BackdropFrame {
    pub fn new(region: Region, bgra: Vec<u8>, captured_at: i64, seq: u64) -> Self {
        debug_assert_eq!(bgra.len() as u64, region.pixels() * 4);
        Self {
            region,
            bgra,
            captured_at,
            seq,
        }
    }
}

/// Counters a source updates from any thread; the test driver reads them without touching
/// the source.
#[derive(Debug, Default)]
pub struct SourceCounters {
    /// Frames the OS delivered to the source (before any filtering).
    pub os_frames: AtomicU64,
    /// Frames the source made available through `take` (new content).
    pub published: AtomicU64,
}

impl SourceCounters {
    pub fn os_frames(&self) -> u64 {
        self.os_frames.load(Ordering::Relaxed)
    }

    pub fn published(&self) -> u64 {
        self.published.load(Ordering::Relaxed)
    }
}

pub trait BackdropSource {
    fn name(&self) -> &'static str;

    /// Starts delivering `region`. Called once, with the glass still hidden (a source that
    /// takes a clean grab does it here). Call `ctx.wake` when the first frame is ready.
    fn start(&mut self, ctx: &SourceContext, region: Region) -> Result<(), String>;

    /// The rectangle the source delivers now.
    fn region(&self) -> Region;

    /// The glass moved or resized: deliver this region from now on. The next frame must
    /// have the new region. (The harness does not move the glass yet; the bars of the
    /// product will.)
    #[allow(dead_code)]
    fn set_region(&mut self, region: Region);

    /// The newest frame not yet taken, if any. Never blocks.
    fn take(&mut self) -> Option<BackdropFrame>;

    /// Gives a frame's buffer back so the next one does not allocate.
    fn recycle(&mut self, _bgra: Vec<u8>) {}

    fn counters(&self) -> Arc<SourceCounters>;

    /// The harness re-raised the glass (z-order): a mirror puts itself right under it.
    fn glass_raised(&mut self) {}

    /// Stops delivery and destroys the source's windows and sessions. Also called on drop
    /// paths, so it must be safe to call twice.
    fn stop(&mut self) {}
}

/// The `--source` values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    /// One clean grab at start (LB0). Not live: must fail the latency test.
    Snapshot,
    /// A live monitor capture that contains our own glass (LB0 control). Must fail purity.
    Monitor,
    /// LB1.
    MirrorBackdrop,
    /// LB2.
    MirrorThumbs,
    /// LB3.
    PerWindow,
}

impl FromStr for SourceKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "snapshot" => Ok(Self::Snapshot),
            "monitor" => Ok(Self::Monitor),
            "mirror-backdrop" => Ok(Self::MirrorBackdrop),
            "mirror-thumbs" => Ok(Self::MirrorThumbs),
            "per-window" => Ok(Self::PerWindow),
            _ => Err(format!(
                "--source wants snapshot, monitor, mirror-backdrop, mirror-thumbs or per-window, not {s}"
            )),
        }
    }
}

/// The one place a new source is added.
pub fn create(kind: SourceKind) -> Result<Box<dyn BackdropSource>, String> {
    match kind {
        SourceKind::Snapshot => Ok(Box::new(crate::snapshot::SnapshotSource::new())),
        SourceKind::Monitor => Ok(Box::new(crate::leaky::LeakyMonitorSource::new())),
        SourceKind::MirrorBackdrop => Ok(Box::new(crate::mirror::MirrorSource::host_backdrop())),
        SourceKind::MirrorThumbs => Err("mirror-thumbs is package LB2, not built yet".into()),
        SourceKind::PerWindow => Err("per-window is package LB3, not built yet".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_parse_and_reject() {
        assert_eq!("snapshot".parse::<SourceKind>(), Ok(SourceKind::Snapshot));
        assert_eq!("monitor".parse::<SourceKind>(), Ok(SourceKind::Monitor));
        assert!("nope".parse::<SourceKind>().is_err());
        assert_eq!("under".parse::<HideMode>(), Ok(HideMode::Under));
        assert!("hide".parse::<HideMode>().is_err());
        assert_eq!("alpha".parse::<HideMode>(), Ok(HideMode::Alpha));
        assert_eq!("every".parse::<PokeMode>(), Ok(PokeMode::Every));
        assert_eq!("none".parse::<PokeMode>(), Ok(PokeMode::None));
        assert!("often".parse::<PokeMode>().is_err());
    }

    #[test]
    fn unbuilt_sources_say_which_package_builds_them() {
        for (kind, package) in [
            (SourceKind::MirrorThumbs, "LB2"),
            (SourceKind::PerWindow, "LB3"),
        ] {
            let err = create(kind).err().expect("not built yet");
            assert!(err.contains(package), "{err}");
        }
    }

    #[test]
    fn wake_is_callable_from_clones() {
        let n = Arc::new(AtomicU64::new(0));
        let n2 = n.clone();
        let wake = Wake::new(move || {
            n2.fetch_add(1, Ordering::SeqCst);
        });
        let w2 = wake.clone();
        wake.call();
        w2.call();
        assert_eq!(n.load(Ordering::SeqCst), 2);
    }
}
