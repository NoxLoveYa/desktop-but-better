//! The frame watcher: a test tool, not part of any source. A Windows.Graphics.Capture
//! session on the monitor with `MinUpdateInterval` 1 ms that reads a few probe pixels of
//! every frame the compositor makes. A monitor frame is what the display shows, so the
//! probes tell what is on screen and when it changed, independently of what the app believes.
//!
//! It runs during tests only (the idle check runs without it). Ideas from glass-preview's
//! `FrameWatcher`.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

use dbb_win::{
    backdrop::capture::{
        item_for_monitor, CaptureSession, D3d, LocalRect, Reader, SessionInfo, SessionOptions,
    },
    monitor::MonitorInfo,
};

use crate::{
    harness::shared::{lock, ErrText},
    measure::{
        anim_trace::ProbePlan,
        lines::{LineProbe, PixelProbe},
    },
};

/// One frame the compositor produced while the watcher ran.
#[derive(Clone, Debug)]
pub struct WatchFrame {
    /// `SystemRelativeTime`, 100 ns, the clock of `win::qpc_100ns`.
    pub time: i64,
    /// RGB at each probe, in the order the probes were given.
    pub px: Vec<[u8; 3]>,
}

pub struct Watcher {
    session: Option<CaptureSession>,
    frames: Arc<Mutex<Vec<WatchFrame>>>,
    pub info: SessionInfo,
}

impl Watcher {
    /// `probes` are monitor-local pixels.
    pub fn start(monitor: MonitorInfo, probes: Vec<(i32, i32)>) -> Result<Self, String> {
        let frames = Arc::new(Mutex::new(Vec::new()));
        let handler_frames = frames.clone();
        let mut reader = PixelProbe::default();
        let session = CaptureSession::start(
            D3d::new().text()?,
            item_for_monitor(monitor.handle).text()?,
            SessionOptions {
                // Do not let the OS thin the frames out: a one-frame gap must show up.
                min_update_100ns: Some(10_000),
                buffers: 4,
                every_frame: true,
                dirty_report: false,
            },
            move |d3d, frame| {
                if let Some(px) = reader.read(d3d, &frame.texture, frame.size, &probes) {
                    lock(&handler_frames).push(WatchFrame {
                        time: frame.time,
                        px,
                    });
                }
            },
        )
        .text()?;
        let info = session.info;
        Ok(Self {
            session: Some(session),
            frames,
            info,
        })
    }

    /// Every frame seen so far.
    pub fn frames(&self) -> Vec<WatchFrame> {
        lock(&self.frames).clone()
    }

    /// The newest frame, without copying the others.
    pub fn last(&self) -> Option<WatchFrame> {
        lock(&self.frames).last().cloned()
    }

    /// Stops the session and returns the frames.
    pub fn finish(mut self) -> Vec<WatchFrame> {
        self.session = None;
        std::mem::take(&mut *lock(&self.frames))
    }
}

/// One compositor frame's pixels of the watched rectangle.
pub struct RegionFrame {
    /// `SystemRelativeTime`, 100 ns, the clock of `win::qpc_100ns`.
    pub time: i64,
    /// BGRA, tightly packed; the part of the rectangle that sticks out of the monitor repeats its edge.
    pub bgra: Vec<u8>,
}

/// LB2b-3: a monitor session at the compositor rate that, while armed, keeps the pixels of one
/// rectangle (the glass's region) of every frame: what the screen showed in the region, frame by
/// frame, to hold against the mirror's frames. Disarmed it reads nothing. A frame arrives only when
/// the screen changed, so a still screen gives none.
pub struct RegionWatcher {
    /// Held for its `Drop`, which stops the session.
    _session: CaptureSession,
    armed: Arc<AtomicBool>,
    frames: Arc<Mutex<Vec<RegionFrame>>>,
    pub info: SessionInfo,
}

impl RegionWatcher {
    pub fn start(monitor: MonitorInfo, rect: LocalRect) -> Result<Self, String> {
        let armed = Arc::new(AtomicBool::new(false));
        let frames: Arc<Mutex<Vec<RegionFrame>>> = Arc::new(Mutex::new(Vec::new()));
        let (handler_armed, handler_frames) = (armed.clone(), frames.clone());
        let mut reader = Reader::default();
        let session = CaptureSession::start(
            D3d::new().text()?,
            item_for_monitor(monitor.handle).text()?,
            SessionOptions {
                min_update_100ns: Some(10_000),
                buffers: 8,
                every_frame: true,
                dirty_report: false,
            },
            move |d3d, frame| {
                if !handler_armed.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(mut bgra) = reader.read(d3d, &frame.texture, frame.size, rect, Vec::new()) {
                    // Opaque, like the mirror's frames (the comparison ignores alpha, and equal
                    // alpha lets it skip identical rows by comparing bytes).
                    for px in bgra.as_chunks_mut::<4>().0 {
                        px[3] = 255;
                    }
                    let mut kept = lock(&handler_frames);
                    // The pool hands the same compositor frame twice now and then.
                    if kept.last().is_none_or(|l| l.time != frame.time) {
                        kept.push(RegionFrame { time: frame.time, bgra });
                    }
                }
            },
        )
        .text()?;
        let info = session.info;
        Ok(Self { _session: session, armed, frames, info })
    }

    /// Starts keeping frames (the ones kept so far are dropped).
    pub fn arm(&self) {
        lock(&self.frames).clear();
        self.armed.store(true, Ordering::SeqCst);
    }

    /// Stops keeping frames and returns the ones of the armed period, oldest first.
    pub fn disarm(&self) -> Vec<RegionFrame> {
        self.armed.store(false, Ordering::SeqCst);
        std::mem::take(&mut *lock(&self.frames))
    }
}

/// The raw lines of one compositor frame (`anim_trace::RawLines` reads them).
pub struct LineFrame {
    /// `SystemRelativeTime`, 100 ns, the clock of `win::qpc_100ns`.
    pub time: i64,
    pub data: Vec<u8>,
}

/// LB2b-2: a monitor session at the compositor rate that, while armed, keeps the rows and columns
/// of a [`ProbePlan`] of every frame (a few hundred KB per frame at most; the analysis runs after
/// the run, so the handler only copies). Disarmed it reads nothing. A frame arrives only when the
/// screen changed, so a still screen gives none.
pub struct LineWatcher {
    /// Held for its `Drop`, which stops the session.
    _session: CaptureSession,
    plan: Arc<Mutex<Option<Arc<ProbePlan>>>>,
    frames: Arc<Mutex<Vec<LineFrame>>>,
    pub info: SessionInfo,
}

impl LineWatcher {
    pub fn start(monitor: MonitorInfo) -> Result<Self, String> {
        let plan: Arc<Mutex<Option<Arc<ProbePlan>>>> = Arc::new(Mutex::new(None));
        let frames = Arc::new(Mutex::new(Vec::new()));
        let (handler_plan, handler_frames) = (plan.clone(), frames.clone());
        let mut reader = LineProbe::default();
        let session = CaptureSession::start(
            D3d::new().text()?,
            item_for_monitor(monitor.handle).text()?,
            SessionOptions {
                min_update_100ns: Some(10_000),
                buffers: 8,
                every_frame: true,
                dirty_report: false,
            },
            move |d3d, frame| {
                let Some(plan) = lock(&handler_plan).clone() else {
                    return;
                };
                if let Some(data) = reader.read(d3d, &frame.texture, &plan, Vec::new()) {
                    lock(&handler_frames).push(LineFrame { time: frame.time, data });
                }
            },
        )
        .text()?;
        let info = session.info;
        Ok(Self { _session: session, plan, frames, info })
    }

    /// Starts keeping the lines of `plan` (frames kept so far are dropped).
    pub fn arm(&self, plan: Arc<ProbePlan>) {
        lock(&self.frames).clear();
        *lock(&self.plan) = Some(plan);
    }

    /// Stops keeping lines and returns the frames of the armed period.
    pub fn disarm(&self) -> Vec<LineFrame> {
        *lock(&self.plan) = None;
        std::mem::take(&mut *lock(&self.frames))
    }
}
