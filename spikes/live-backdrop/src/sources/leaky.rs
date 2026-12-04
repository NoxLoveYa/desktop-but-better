//! LB0 control source: a live capture of the whole monitor, region read out of every frame.
//!
//! It is live, but it captures our own glass (the very feedback loop `docs/live-backdrop.md`
//! describes), so the purity check (A6) must catch it: with the glass drawn solid magenta,
//! magenta shows up in the frames. It exists to prove the check can fail. A frame is only
//! published when its pixels differ from the last one, which breaks the redraw loop that
//! feedback would otherwise start.

use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};

use dbb_win::{
    backdrop::{
        capture::{
            item_for_monitor, CaptureSession, D3d, FrameView, Reader, SessionOptions,
        },
        BackdropError, BackdropFrame, BackdropSource, Region, SourceContext, SourceCounters, Wake,
    },
    monitor::MonitorInfo,
};

use crate::harness::{layout::RegionExt, shared::lock};

struct Shared {
    region: Mutex<Region>,
    slot: Mutex<Option<BackdropFrame>>,
    spare: Mutex<Vec<u8>>,
    seq: AtomicU64,
}

/// What the capture handler owns.
struct Handler {
    shared: Arc<Shared>,
    counters: Arc<SourceCounters>,
    wake: Wake,
    monitor: MonitorInfo,
    reader: Reader,
    last: Vec<u8>,
}

impl Handler {
    fn on_frame(&mut self, d3d: &D3d, frame: &FrameView) {
        self.counters.os_frames.fetch_add(1, Ordering::Relaxed);
        let region = *lock(&self.shared.region);
        let spare = std::mem::take(&mut *lock(&self.shared.spare));
        let Some(bgra) = self.reader.read(
            d3d,
            &frame.texture,
            frame.size,
            region.to_local(&self.monitor),
            spare,
        ) else {
            return;
        };
        if self.last == bgra {
            *lock(&self.shared.spare) = bgra;
            return;
        }
        self.last.clear();
        self.last.extend_from_slice(&bgra);
        let seq = self.shared.seq.fetch_add(1, Ordering::Relaxed) + 1;
        self.counters.published.fetch_add(1, Ordering::Relaxed);
        let published = BackdropFrame::new(region, bgra, frame.time, seq);
        if let Some(old) = lock(&self.shared.slot).replace(published) {
            if let Some(bgra) = old.into_bgra() {
                *lock(&self.shared.spare) = bgra;
            }
        }
        self.wake.call();
    }
}

pub struct LeakyMonitorSource {
    shared: Arc<Shared>,
    session: Option<CaptureSession>,
    counters: Arc<SourceCounters>,
}

impl LeakyMonitorSource {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(Shared {
                region: Mutex::new(Region {
                    x: 0,
                    y: 0,
                    w: 0,
                    h: 0,
                }),
                slot: Mutex::new(None),
                spare: Mutex::new(Vec::new()),
                seq: AtomicU64::new(0),
            }),
            session: None,
            counters: Arc::new(SourceCounters::default()),
        }
    }
}

impl Default for LeakyMonitorSource {
    fn default() -> Self {
        Self::new()
    }
}

impl BackdropSource for LeakyMonitorSource {
    fn name(&self) -> &'static str {
        "monitor (leaky control)"
    }

    fn start(&mut self, ctx: &SourceContext, region: Region) -> Result<(), BackdropError> {
        *lock(&self.shared.region) = region;
        let mut handler = Handler {
            shared: self.shared.clone(),
            counters: self.counters.clone(),
            wake: ctx.wake.clone(),
            monitor: ctx.monitor,
            reader: Reader::default(),
            last: Vec::new(),
        };
        self.session = Some(CaptureSession::start(
            D3d::new()?,
            item_for_monitor(ctx.monitor.handle)?,
            SessionOptions {
                min_update_100ns: Some(10_000),
                buffers: 3,
                every_frame: false,
                dirty_report: false,
            },
            move |d3d, frame| handler.on_frame(d3d, frame),
        )?);
        Ok(())
    }

    fn region(&self) -> Region {
        *lock(&self.shared.region)
    }

    fn set_region(&mut self, region: Region) -> Result<(), BackdropError> {
        *lock(&self.shared.region) = region;
        Ok(())
    }

    fn take(&mut self) -> Option<BackdropFrame> {
        lock(&self.shared.slot).take()
    }

    fn recycle(&mut self, bgra: Vec<u8>) {
        *lock(&self.shared.spare) = bgra;
    }

    fn counters(&self) -> Arc<SourceCounters> {
        self.counters.clone()
    }

    fn stop(&mut self) {
        self.session = None;
    }
}
