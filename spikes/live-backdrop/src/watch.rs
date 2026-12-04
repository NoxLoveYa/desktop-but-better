//! The frame watcher: a test tool, not part of any source. A Windows.Graphics.Capture
//! session on the monitor with `MinUpdateInterval` 1 ms that reads a few probe pixels of
//! every frame the compositor makes. A monitor frame is what the display shows, so the
//! probes tell what is on screen and when it changed, independently of what the app believes.
//!
//! It runs during tests only (the idle check runs without it). Ideas from glass-preview's
//! `FrameWatcher`.

use std::sync::{Arc, Mutex};

use crate::sys::{
    capture::{
        item_for_monitor, lock, CaptureSession, D3d, PixelProbe, SessionInfo, SessionOptions,
    },
    win::MonitorInfo,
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
            D3d::new()?,
            item_for_monitor(monitor.handle)?,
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
        )?;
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
