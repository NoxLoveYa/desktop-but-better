//! [`WindowFeed`]: a `CreateForWindow` capture session turned into a stream of [`BackdropFrame`]s,
//! the capture half of the thumbnail mirror.
//!
//! One session, region-sized, no cursor, no border, dirty regions reported, `MinUpdateInterval`
//! 1 ms (LB2 found that a cap equal to the refresh period drops about one frame in five: a frame
//! that arrives a little early is skipped). The pool thread handles each frame:
//!
//! * a frame that reports no dirty rectangle is not read (counted as `clean`), except the first;
//! * **CPU path**: the pixels are read back, the monitor's edge is repeated over the part of the
//!   region that sticks out of the monitor, alpha is forced to 255 and the frame is parked in a
//!   one-slot mailbox;
//! * **GPU path**: the frame is copied into a slot of the shared ring
//!   ([`SharedRing`]) by the copy plan, a fence is signalled and the UI thread takes the slot.
//!
//! Either way a newer frame replaces an unread one, so `take` always returns the newest.
//!
//! A [`FrameTap`] (tests only) sees every OS frame: while it wants pixels the clean frames are read
//! too, and on the GPU path each published slot is read back for it.

use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};

use windows::{
    core::IInspectable,
    Foundation::TypedEventHandler,
    Graphics::Capture::GraphicsCaptureItem,
};

use super::{
    capture::{
        item_for_window, lock, CaptureSession, D3d, FrameView, LocalRect, Reader, SessionOptions,
    },
    error::Result,
    frame::BackdropFrame,
    geometry::{valid_rect, Region},
    share::{fill_off_monitor, plan_copies, CopyOp, GpuHandles, RingStats, SharedRing},
    source::{SourceCounters, Wake},
    tap::{FrameTap, TapFrame},
};
use crate::monitor::MonitorInfo;

/// `MinUpdateInterval` of the session: 1 ms, in 100 ns units.
const MIN_UPDATE_100NS: i64 = 10_000;

/// Frames in the capture pool.
const POOL_BUFFERS: i32 = 3;

/// What the pool thread and the UI thread share.
struct Shared {
    region: Mutex<Region>,
    slot: Mutex<Option<BackdropFrame>>,
    spare: Mutex<Vec<u8>>,
    seq: AtomicU64,
}

/// Owns the pool-thread side: everything the per-frame closure touches.
struct Handler {
    shared: Arc<Shared>,
    counters: Arc<SourceCounters>,
    wake: Wake,
    monitor: MonitorInfo,
    reader: Reader,
    published: u64,
    /// The GPU path: frames go into the shared ring instead of a CPU buffer.
    ring: Option<Arc<SharedRing>>,
    /// The copy plan of the GPU path for the region it was made for.
    plan: Option<(Region, Vec<CopyOp>)>,
    tap: Option<Arc<dyn FrameTap>>,
}

impl Handler {
    fn on_frame(&mut self, d3d: &D3d, frame: &FrameView) {
        let c = &self.counters;
        c.os_frames.fetch_add(1, Ordering::Relaxed);
        c.skipped
            .fetch_add(u64::from(frame.skipped_before), Ordering::Relaxed);
        let region = *lock(&self.shared.region);
        let first = self.published == 0;
        if frame.dirty_count == Some(0) && !first && !self.tapping() {
            c.clean.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let size_ok = frame.size == (region.w, region.h);
        if !size_ok {
            c.size_mismatch.fetch_add(1, Ordering::Relaxed);
        }
        match self.ring.clone() {
            Some(ring) if size_ok => self.on_frame_gpu(d3d, frame, &ring, region),
            // The ring's textures have the size of the region: a frame of another size cannot be
            // copied into them.
            Some(_) => {}
            None => self.on_frame_cpu(d3d, frame, region),
        }
    }

    /// Whether the tap wants the pixels of this frame.
    fn tapping(&self) -> bool {
        self.tap.as_ref().is_some_and(|t| t.wants_pixels())
    }

    /// One frame through the shared GPU ring. No pixel leaves the GPU: the per-frame work is the
    /// D3D11 copies of [`plan_copies`], one fence signal and the wake-up. A tap reads the slot back
    /// afterwards, once the frame is published.
    fn on_frame_gpu(&mut self, d3d: &D3d, frame: &FrameView, ring: &Arc<SharedRing>, region: Region) {
        if !matches!(&self.plan, Some((r, _)) if *r == region) {
            let ops = valid_rect(region, &self.monitor)
                .map_or_else(Vec::new, |v| plan_copies(region.w, region.h, v));
            self.plan = Some((region, ops));
        }
        let ops = self.plan.as_ref().map_or(&[][..], |(_, o)| o.as_slice());
        let Some((_, slot)) = ring.write(&frame.texture, ops, frame.time, region) else {
            return;
        };
        self.published += 1;
        self.counters.published.fetch_add(1, Ordering::Relaxed);
        self.wake.call();
        if self.tapping() {
            self.tap_gpu_slot(d3d, frame, ring, slot, region);
        }
    }

    /// Reads the slot a frame was just copied into and hands it to the tap.
    fn tap_gpu_slot(&mut self, d3d: &D3d, frame: &FrameView, ring: &SharedRing, slot: usize, region: Region) {
        let spare = std::mem::take(&mut *lock(&self.shared.spare));
        let rect = LocalRect { x: 0, y: 0, w: region.w, h: region.h };
        let slot_texture = ring.slot_texture(slot);
        let Some(bgra) = self.reader.read(d3d, slot_texture, frame.size, rect, spare) else {
            return;
        };
        self.show_tap(frame.time, region, true, &bgra);
        *lock(&self.shared.spare) = bgra;
    }

    /// Hands pixels to the tap.
    fn show_tap(&self, time: i64, region: Region, gpu: bool, bgra: &[u8]) {
        if let Some(tap) = &self.tap {
            tap.frame(&TapFrame { time, region, valid: valid_rect(region, &self.monitor), gpu, bgra });
        }
    }

    /// One frame through CPU memory.
    fn on_frame_cpu(&mut self, d3d: &D3d, frame: &FrameView, region: Region) {
        let spare = std::mem::take(&mut *lock(&self.shared.spare));
        let rect = LocalRect {
            x: 0,
            y: 0,
            w: region.w,
            h: region.h,
        };
        let Some(mut bgra) = self
            .reader
            .read(d3d, &frame.texture, frame.size, rect, spare)
        else {
            return;
        };
        if self.tapping() {
            self.show_tap(frame.time, region, false, &bgra);
        }
        if let Some(v) = valid_rect(region, &self.monitor) {
            fill_off_monitor(&mut bgra, region.w, region.h, v);
        }
        for px in bgra.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        self.published += 1;
        self.counters.published.fetch_add(1, Ordering::Relaxed);
        let seq = self.shared.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let published = BackdropFrame::new(region, bgra, frame.time, seq);
        if let Some(old) = lock(&self.shared.slot).replace(published) {
            if let Some(bgra) = old.into_bgra() {
                *lock(&self.shared.spare) = bgra;
            }
        }
        self.wake.call();
    }
}

/// The capture session of one window and its mailbox.
pub struct WindowFeed {
    shared: Arc<Shared>,
    session: Option<CaptureSession>,
    ring: Option<Arc<SharedRing>>,
    /// The item and the token of its `Closed` handler (`SourceCounters::closed`).
    closed_hook: Option<(GraphicsCaptureItem, i64)>,
}

impl WindowFeed {
    /// Starts a session on `hwnd` (the mirror window, `HWND` as an integer); `region` is what the
    /// window covers and `monitor` the monitor the glass is on. With `gpu`, frames stay on the GPU
    /// ([`SharedRing`]); without it they are read back.
    pub fn start(
        hwnd: isize,
        region: Region,
        monitor: MonitorInfo,
        wake: Wake,
        counters: Arc<SourceCounters>,
        gpu: Option<GpuHandles>,
        tap: Option<Arc<dyn FrameTap>>,
    ) -> Result<Self> {
        let shared = Arc::new(Shared {
            region: Mutex::new(region),
            slot: Mutex::new(None),
            spare: Mutex::new(Vec::new()),
            seq: AtomicU64::new(0),
        });
        // The GPU path: the capture device must be on the glass's adapter, and the shared ring is
        // made on it before the session starts.
        let (d3d, ring) = match &gpu {
            Some(handles) => {
                let d3d = D3d::on_adapter(handles.adapter_luid()?)?;
                let ring = SharedRing::new(handles, &d3d, (region.w, region.h))?;
                (d3d, Some(ring))
            }
            None => (D3d::new()?, None),
        };
        counters.reset_closed();
        let (closed_counters, closed_wake) = (counters.clone(), wake.clone());
        let mut handler = Handler {
            shared: shared.clone(),
            counters,
            wake,
            monitor,
            reader: Reader::default(),
            published: 0,
            ring: ring.clone(),
            plan: None,
            tap,
        };
        let item = item_for_window(hwnd)?;
        // The item closes when the secure desktop takes over (Win+L, a UAC prompt) or the window is gone: the session
        // then delivers nothing more, and the owner needs to hear of it (it cannot tell that from an idle desktop).
        let closed_hook = item
            .Closed(&TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
                closed_counters.closed.store(true, Ordering::Release);
                closed_wake.call();
                Ok(())
            }))
            .ok()
            .map(|token| (item.clone(), token));
        let session = CaptureSession::start(
            d3d,
            item,
            SessionOptions {
                min_update_100ns: Some(MIN_UPDATE_100NS),
                buffers: POOL_BUFFERS,
                every_frame: false,
                dirty_report: true,
            },
            move |d3d, frame| handler.on_frame(d3d, frame),
        )?;
        Ok(Self {
            shared,
            session: Some(session),
            ring,
            closed_hook,
        })
    }

    /// The newest frame not yet taken.
    pub fn take(&mut self) -> Option<BackdropFrame> {
        if let Some(ring) = &self.ring {
            let frame = ring.take()?;
            let (time, region) = (frame.time, frame.region);
            return Some(BackdropFrame::gpu(region, frame, time));
        }
        lock(&self.shared.slot).take()
    }

    /// Tags the frames captured from now on with `region`, a move of the same size: the session
    /// and the ring stay. A frame already captured keeps the region it was captured for.
    pub fn set_region(&self, region: Region) {
        *lock(&self.shared.region) = region;
    }

    /// Gives a CPU buffer back for the next frame.
    pub fn recycle(&mut self, bgra: Vec<u8>) {
        *lock(&self.shared.spare) = bgra;
    }

    /// What the GPU ring counted; `None` on the CPU path.
    pub fn ring_stats(&self) -> Option<RingStats> {
        self.ring.as_ref().map(|r| r.stats())
    }

    /// Stops the session (no handler call starts after this returns); the frame already parked
    /// stays available.
    pub fn stop(&mut self) {
        self.session = None;
        if let Some((item, token)) = self.closed_hook.take() {
            let _ = item.RemoveClosed(token);
        }
    }
}

impl Drop for WindowFeed {
    fn drop(&mut self) {
        self.stop();
    }
}
