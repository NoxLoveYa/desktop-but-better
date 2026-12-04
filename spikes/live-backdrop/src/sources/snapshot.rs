//! One clean grab of the monitor: the LB0 reference source, and the "clean monitor grab"
//! the fidelity test compares a live source against.
//!
//! The grab starts a Windows.Graphics.Capture session on the monitor, waits for the first
//! frame composed at or after a given time, copies it into a texture of our own and stops
//! the session. Nothing keeps capturing afterwards, so the backdrop is exact when taken and
//! stale a frame later: the snapshot source must FAIL the latency test (`--test drag`).

use std::{
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

use windows::Win32::Graphics::Direct3D11::{
    ID3D11Texture2D, D3D11_BIND_FLAG, D3D11_RESOURCE_MISC_FLAG, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT,
};

use dbb_win::{
    backdrop::{
        capture::{item_for_monitor, CaptureSession, D3d, LocalRect, Reader, SessionOptions},
        BackdropError, BackdropFrame, BackdropSource, Region, SourceContext, SourceCounters, Wake,
    },
    clock::qpc_100ns,
    monitor::MonitorInfo,
};

use crate::{
    harness::{layout::RegionExt, shared::lock},
    measure::{anim_trace::ProbePlan, lines::LineProbe},
};

const FIRST_FRAME_TIMEOUT: Duration = Duration::from_millis(1500);

/// A full monitor frame kept as a GPU texture of ours.
pub struct Grabbed {
    d3d: D3d,
    texture: ID3D11Texture2D,
    pub size: (u32, u32),
    reader: Reader,
    /// `SystemRelativeTime` of the frame.
    pub time: i64,
}

impl Grabbed {
    /// The strips of `plan` as `anim_trace::RawLines` bytes (the control measurement of LB2b-2).
    pub fn read_lines(
        &mut self,
        probe: &mut LineProbe,
        plan: &ProbePlan,
    ) -> Option<Vec<u8>> {
        probe.read(&self.d3d, &self.texture, plan, Vec::new())
    }

    /// The rectangle (monitor-local pixels) as BGRA; edge pixels repeat outside the monitor.
    pub fn read(&mut self, rect: LocalRect, spare: Vec<u8>) -> Option<Vec<u8>> {
        self.reader
            .read(&self.d3d, &self.texture, self.size, rect, spare)
    }
}

/// Grabs the first frame of `monitor` composed at or after `min_time` (`win::qpc_100ns`
/// units; `i64::MIN` takes whatever comes first).
pub fn grab_monitor(monitor: MonitorInfo, min_time: i64) -> Result<Grabbed, BackdropError> {
    let d3d = D3d::new()?;
    let item = item_for_monitor(monitor.handle)?;
    type Slot = Option<(ID3D11Texture2D, (u32, u32), i64)>;
    let slot: Arc<(Mutex<Slot>, Condvar)> = Arc::new((Mutex::new(None), Condvar::new()));
    let handler_slot = slot.clone();
    let session = CaptureSession::start(
        d3d.clone(),
        item,
        SessionOptions {
            min_update_100ns: None,
            buffers: 2,
            every_frame: false,
            dirty_report: false,
        },
        move |d3d, frame| {
            let (cell, ready) = &*handler_slot;
            let mut cell = lock(cell);
            if cell.is_some() || frame.time < min_time {
                return;
            }
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { frame.texture.GetDesc(&mut desc) };
            desc.Usage = D3D11_USAGE_DEFAULT;
            desc.BindFlags = D3D11_BIND_FLAG(0).0 as u32;
            desc.CPUAccessFlags = 0;
            desc.MiscFlags = D3D11_RESOURCE_MISC_FLAG(0).0 as u32;
            let mut own = None;
            if unsafe { d3d.device.CreateTexture2D(&desc, None, Some(&mut own)) }.is_err() {
                return;
            }
            let Some(own) = own else {
                return;
            };
            unsafe {
                d3d.context.CopyResource(&own, &frame.texture);
                d3d.context.Flush();
            }
            *cell = Some((own, frame.size, frame.time));
            ready.notify_all();
        },
    )?;

    let (cell, ready) = &*slot;
    let deadline = std::time::Instant::now() + FIRST_FRAME_TIMEOUT;
    let mut guard = lock(cell);
    while guard.is_none() {
        let now = std::time::Instant::now();
        if now >= deadline {
            return Err(BackdropError::Missing("no capture frame within 1500 ms"));
        }
        guard = ready
            .wait_timeout(guard, deadline - now)
            .map(|(g, _)| g)
            .unwrap_or_else(|p| p.into_inner().0);
    }
    let (texture, size, time) = guard.take().ok_or(BackdropError::Missing("frame vanished"))?;
    drop(guard);
    drop(session);
    Ok(Grabbed {
        d3d,
        texture,
        size,
        reader: Reader::default(),
        time,
    })
}

/// The LB0 source: one grab at `start`, re-read for a new region, never updated.
pub struct SnapshotSource {
    region: Region,
    monitor: Option<MonitorInfo>,
    grabbed: Option<Grabbed>,
    pending: Option<BackdropFrame>,
    spare: Vec<u8>,
    seq: u64,
    wake: Option<Wake>,
    counters: Arc<SourceCounters>,
}

impl SnapshotSource {
    pub fn new() -> Self {
        Self {
            region: Region {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            },
            monitor: None,
            grabbed: None,
            pending: None,
            spare: Vec::new(),
            seq: 0,
            wake: None,
            counters: Arc::new(SourceCounters::default()),
        }
    }

    fn publish(&mut self) {
        let (Some(grabbed), Some(monitor)) = (self.grabbed.as_mut(), self.monitor) else {
            return;
        };
        let spare = std::mem::take(&mut self.spare);
        let Some(bgra) = grabbed.read(self.region.to_local(&monitor), spare) else {
            return;
        };
        self.seq += 1;
        self.pending = Some(BackdropFrame::new(self.region, bgra, 0, self.seq));
        self.counters
            .published
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Some(wake) = &self.wake {
            wake.call();
        }
    }
}

impl Default for SnapshotSource {
    fn default() -> Self {
        Self::new()
    }
}

impl BackdropSource for SnapshotSource {
    fn name(&self) -> &'static str {
        "snapshot"
    }

    fn start(&mut self, ctx: &SourceContext, region: Region) -> Result<(), BackdropError> {
        // The glass is hidden and was never on screen: the grab is clean.
        let grabbed = grab_monitor(ctx.monitor, i64::MIN)?;
        self.counters
            .os_frames
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        println!(
            "snapshot: grabbed {}x{} at {} ms of its own clock",
            grabbed.size.0,
            grabbed.size.1,
            (qpc_100ns() - grabbed.time) / 10_000
        );
        self.region = region;
        self.monitor = Some(ctx.monitor);
        self.grabbed = Some(grabbed);
        self.wake = Some(ctx.wake.clone());
        self.publish();
        Ok(())
    }

    fn region(&self) -> Region {
        self.region
    }

    fn set_region(&mut self, region: Region) -> Result<(), BackdropError> {
        if region != self.region {
            self.region = region;
            self.publish();
        }
        Ok(())
    }

    fn take(&mut self) -> Option<BackdropFrame> {
        self.pending.take()
    }

    fn recycle(&mut self, bgra: Vec<u8>) {
        self.spare = bgra;
    }

    fn counters(&self) -> Arc<SourceCounters> {
        self.counters.clone()
    }

    fn stop(&mut self) {
        self.grabbed = None;
        self.pending = None;
    }
}
