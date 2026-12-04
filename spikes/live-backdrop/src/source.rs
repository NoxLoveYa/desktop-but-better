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
    share::{GpuFrame, GpuHandles},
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
    /// Windows of ours that are never part of the backdrop (the glass and its input
    /// window); the mirror adds itself.
    pub own_windows: Vec<isize>,
    pub hide: HideMode,
    pub poke: PokeMode,
    /// Register every window the source creates, for the A1 check.
    pub registry: Registry,
    pub wake: Wake,
    /// The `--out` directory: a source may drop diagnostic pictures there.
    pub out: PathBuf,
    /// The glass's wgpu device and queue when the GPU path is on (`--gpu-path on`, the default):
    /// a source that can deliver [`FrameData::Gpu`] frames does; `None` means CPU frames.
    pub gpu: Option<GpuHandles>,
    /// The glass's frame cap (presents per second, 0 = none): the window animations of the thumbnail
    /// mirror tick at most this often (LB2b-3), since the bar never shows more.
    pub anim_fps_cap: u32,
}

/// The pixels of a frame: in CPU memory (the LB0 to LB2 path, uploaded with `write_texture`) or in a
/// slot of the shared GPU ring (LB4: never touched by the CPU).
#[derive(Debug)]
pub enum FrameData {
    /// BGRA, tightly packed (`region.w * region.h * 4` bytes).
    Cpu(Vec<u8>),
    Gpu(GpuFrame),
}

/// One delivered backdrop: `region` of the virtual desktop. Pixels outside the monitor repeat its
/// edge (on the CPU for [`FrameData::Cpu`], by the copy plan of `share.rs` for [`FrameData::Gpu`]).
#[derive(Debug)]
#[non_exhaustive]
pub struct BackdropFrame {
    pub region: Region,
    pub data: FrameData,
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
            data: FrameData::Cpu(bgra),
            captured_at,
            seq,
        }
    }

    pub fn gpu(region: Region, frame: GpuFrame, captured_at: i64) -> Self {
        let seq = frame.seq;
        Self {
            region,
            data: FrameData::Gpu(frame),
            captured_at,
            seq,
        }
    }

    /// The CPU pixels; empty for a GPU frame (the tests that need pixels of a GPU frame read
    /// the glass's backdrop texture back instead).
    pub fn bgra(&self) -> &[u8] {
        match &self.data {
            FrameData::Cpu(b) => b,
            FrameData::Gpu(_) => &[],
        }
    }

    /// The CPU buffer, to give back to the source for reuse; `None` for a GPU frame.
    pub fn into_bgra(self) -> Option<Vec<u8>> {
        match self.data {
            FrameData::Cpu(b) => Some(b),
            FrameData::Gpu(_) => None,
        }
    }
}

/// A CPU copy of a delivered frame (what the tests keep).
#[derive(Clone, Debug)]
pub struct CpuFrame {
    pub region: Region,
    pub bgra: Vec<u8>,
}

/// A pixel of the source's region, in region-local pixels, read from every OS frame.
pub type ProbePoint = (u32, u32);

/// The colours at the probe points of one OS frame.
#[derive(Clone, Debug)]
pub struct ProbeSample {
    /// `SystemRelativeTime` of the OS frame, 100 ns, the clock of `win::qpc_100ns`.
    pub time: i64,
    pub rgb: Vec<[u8; 3]>,
    /// Smallest alpha at the probe points (what DWM drew into the window: 255 where a
    /// thumbnail covers, 0 where nothing does).
    pub alpha_min: u8,
}

/// A test asks the source to record, for every frame the OS delivers (not only the ones the
/// harness takes), the colour at a few points. While it is on, the source also reads frames
/// the dirty-region report calls clean.
#[derive(Debug, Default)]
pub struct ProbeLog {
    on: std::sync::atomic::AtomicBool,
    points: std::sync::Mutex<Vec<ProbePoint>>,
    samples: std::sync::Mutex<Vec<ProbeSample>>,
}

impl ProbeLog {
    pub fn start(&self, points: Vec<ProbePoint>) {
        *self.points.lock().unwrap_or_else(|p| p.into_inner()) = points;
        self.samples.lock().unwrap_or_else(|p| p.into_inner()).clear();
        self.on.store(true, Ordering::SeqCst);
    }

    /// Stops recording and returns the samples.
    pub fn finish(&self) -> Vec<ProbeSample> {
        self.on.store(false, Ordering::SeqCst);
        std::mem::take(&mut *self.samples.lock().unwrap_or_else(|p| p.into_inner()))
    }

    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    pub fn points(&self) -> Vec<ProbePoint> {
        self.points.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn push(&self, sample: ProbeSample) {
        self.samples.lock().unwrap_or_else(|p| p.into_inner()).push(sample);
    }
}

/// The last few frames the OS delivered, in full, with their capture times (tests only):
/// the fidelity tests compare the clean monitor grab with the mirror frame of the *same*
/// compositor frame, so live content behind the glass does not count as a difference.
#[derive(Debug, Default)]
pub struct FrameRing {
    on: std::sync::atomic::AtomicBool,
    /// How many frames to keep (0: `RING_LEN`).
    capacity: std::sync::atomic::AtomicUsize,
    frames: std::sync::Mutex<std::collections::VecDeque<(i64, Vec<u8>)>>,
}

/// How many frames the ring keeps unless a test asks for more.
const RING_LEN: usize = 64;

impl FrameRing {
    pub fn start(&self) {
        self.start_with_capacity(RING_LEN);
    }

    /// Starts the ring keeping the last `capacity` frames (the animation test records every frame
    /// of 0.45 s: 126 at 280 Hz).
    pub fn start_with_capacity(&self, capacity: usize) {
        self.frames.lock().unwrap_or_else(|p| p.into_inner()).clear();
        self.capacity.store(capacity.max(1), Ordering::SeqCst);
        self.on.store(true, Ordering::SeqCst);
    }

    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    pub fn push(&self, time: i64, bgra: &[u8]) {
        let capacity = match self.capacity.load(Ordering::Relaxed) {
            0 => RING_LEN,
            n => n,
        };
        let mut frames = self.frames.lock().unwrap_or_else(|p| p.into_inner());
        while frames.len() >= capacity {
            frames.pop_front();
        }
        frames.push_back((time, bgra.to_vec()));
    }

    /// Every kept frame with its capture time, oldest first, emptying the ring.
    pub fn drain(&self) -> Vec<(i64, Vec<u8>)> {
        self.frames
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .drain(..)
            .collect()
    }

    /// Stops keeping frames (the kept ones stay).
    pub fn stop(&self) {
        self.on.store(false, Ordering::SeqCst);
    }

    /// The frame whose capture time is closest to `time`, and how far from it (100 ns).
    pub fn closest(&self, time: i64) -> Option<(Vec<u8>, i64)> {
        let frames = self.frames.lock().unwrap_or_else(|p| p.into_inner());
        frames
            .iter()
            .min_by_key(|(t, _)| (t - time).abs())
            .map(|(t, f)| (f.clone(), t - time))
    }

    /// The capture time of a kept frame whose colours equal `bgra`, pixel for pixel (alpha ignored).
    pub fn find_equal(&self, bgra: &[u8]) -> Option<i64> {
        let frames = self.frames.lock().unwrap_or_else(|p| p.into_inner());
        frames
            .iter()
            .rev()
            .find(|(_, f)| {
                f.len() == bgra.len()
                    && f.as_chunks::<4>()
                        .0
                        .iter()
                        .zip(bgra.as_chunks::<4>().0)
                        .all(|(a, b)| a[..3] == b[..3])
            })
            .map(|(t, _)| *t)
    }

    /// Every kept frame whose capture time is within `span` (100 ns) of `time`, as `(offset,
    /// frame)` with the offset from `time`.
    pub fn around(&self, time: i64, span: i64) -> Vec<(i64, Vec<u8>)> {
        let frames = self.frames.lock().unwrap_or_else(|p| p.into_inner());
        frames
            .iter()
            .filter(|(t, _)| (t - time).abs() <= span)
            .map(|(t, f)| (t - time, f.clone()))
            .collect()
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.frames.lock().unwrap_or_else(|p| p.into_inner()).len()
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
    /// Frames the OS delivered that were closed unread because the handler was still busy
    /// with an older one (a source slower than the compositor drops frames here).
    pub skipped: AtomicU64,
    /// Per-OS-frame colour probes (tests only).
    pub probe: ProbeLog,
    /// The last few full frames (tests only).
    pub ring: FrameRing,
    /// The thumbnail mirror's tracker (animation counters, thumbnail count), set when it starts.
    pub tracker: std::sync::Mutex<Option<Arc<crate::thumb_tracker::TrackerShared>>>,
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

    /// Option B (a fullscreen app covers the bar's monitor): stop capturing and drop every
    /// per-window resource that costs DWM or the CPU something. No frame is delivered until
    /// [`resume`](Self::resume); the last one the harness took stays on the glass.
    fn suspend(&mut self) {}

    /// Leaves option B: capture again; the next frame is a live one.
    fn resume(&mut self) -> Result<(), String> {
        Ok(())
    }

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
        SourceKind::MirrorThumbs => Ok(Box::new(crate::mirror::MirrorSource::thumbnails())),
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
        let err = create(SourceKind::PerWindow).err().expect("not built yet");
        assert!(err.contains("LB3"), "{err}");
        assert!(create(SourceKind::MirrorThumbs).is_ok());
    }

    #[test]
    fn ring_keeps_the_newest_and_finds_the_closest() {
        let ring = FrameRing::default();
        assert!(ring.closest(5).is_none());
        for t in 0..(RING_LEN as i64 + 10) {
            ring.push(t * 10, &[t as u8]);
        }
        assert_eq!(ring.len(), RING_LEN);
        // The oldest ten were dropped; time 123 is closest to frame 12 (time 120).
        let (f, dt) = ring.closest(123).unwrap();
        assert_eq!((f[0], dt), (12, -3));
        // A time before the oldest kept frame gives the oldest.
        assert_eq!(ring.closest(0).unwrap().0[0], 10);
        let (f, dt) = ring.closest(1_000_000).unwrap();
        assert_eq!(f[0] as usize, RING_LEN + 9);
        assert!(dt < 0);
        // Frames within a span of a time, with their offsets.
        let near = ring.around(123, 30);
        assert_eq!(near.iter().map(|(dt, _)| *dt).collect::<Vec<_>>(), vec![-23, -13, -3, 7, 17, 27]);
        assert!(!ring.is_on());
        ring.start();
        assert!(ring.is_on() && ring.len() == 0);
    }

    #[test]
    fn probe_log_records_only_while_on() {
        let log = ProbeLog::default();
        assert!(!log.is_on());
        log.start(vec![(1, 2)]);
        assert!(log.is_on());
        assert_eq!(log.points(), vec![(1, 2)]);
        log.push(ProbeSample {
            time: 5,
            rgb: vec![[1, 2, 3]],
            alpha_min: 255,
        });
        let got = log.finish();
        assert!(!log.is_on());
        assert_eq!(got.len(), 1);
        assert!(log.finish().is_empty());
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
