//! A `CreateForWindow` capture session turned into a stream of `BackdropFrame`s: the capture
//! half of the LB1 mirror source.
//!
//! One session, region-sized, `IsCursorCaptureEnabled = false`, `IsBorderRequired = false`,
//! `DirtyRegionMode = ReportOnly`, `MinUpdateInterval` = one refresh period. The pool thread
//! reads the window's pixels, repeats the monitor's edge over the part of the region that
//! sticks out of the monitor (like the monitor readers), forces alpha to 255 and parks the
//! frame in a one-slot mailbox; the UI thread takes it in `take`.
//!
//! Dirty-region bookkeeping: a frame that reports no dirty rectangle is not read back
//! (counted as `clean`), except the first. With `LB_VERIFY_DIRTY=1` such frames are read
//! anyway and compared with the last published one, to prove the skip loses nothing.
//!
//! Diagnostics for the content gate: the first frames' statistics (alpha, luma mean and
//! standard deviation) are printed and the first frame goes to `out/` as two BMPs (colour,
//! and alpha as grey).

use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};

use crate::{
    layout::Region,
    selftest::{
        analysis::{crop, fill_off_monitor, frame_stats, FrameStats},
        dump::write_bmp,
    },
    share::{plan_copies, CopyOp, GpuHandles, SharedRing},
    source::{BackdropFrame, ProbeSample, SourceCounters, Wake},
    sys::{
        capture::{
            item_for_window, lock, CaptureSession, D3d, FrameView, LocalRect, Reader, SessionOptions,
        },
        cpu::current_thread_cycles,
        win::MonitorInfo,
    },
};

/// What the capture handler counted, printed when the source stops.
#[derive(Debug, Default, Clone)]
pub struct FeedStats {
    pub os_frames: u64,
    /// Frames the handler did the per-frame work for (a frame without a dirty rectangle is not one).
    pub handled: u64,
    /// TSC cycles the pool thread spent in the handler for those frames (the GPU path: the
    /// copies, the signal, the hand-over; the test-only probe and ring reads are not counted).
    pub handler_cycles: u64,
    pub handler_max_cycles: u64,
    /// `LB_VERIFY_GPU=1` only: GPU frames compared with the CPU reference, and the ones that differed.
    pub gpu_verified: u64,
    pub gpu_mismatched: u64,
    /// Frames with no dirty rectangle, not read back.
    pub clean: u64,
    /// `LB_VERIFY_DIRTY` only: a frame without dirty rectangles whose pixels did change.
    pub dirty_misses: u64,
    /// `LB_VERIFY_DIRTY` only: a frame with dirty rectangles whose pixels did not change.
    pub dirty_false_alarms: u64,
    /// Frames whose texture was not the size of the region.
    pub size_mismatch: u64,
    pub published: u64,
    /// Frames still partly transparent (the host backdrop's fade-in), not published.
    pub unsettled: u64,
    /// Time from the session start to the first published frame.
    pub settle_ms: Option<u64>,
}

/// Smallest alpha over the on-monitor part of a frame at which it counts as settled.
const READY_ALPHA: u8 = 250;

struct Shared {
    region: Mutex<Region>,
    slot: Mutex<Option<BackdropFrame>>,
    spare: Mutex<Vec<u8>>,
    seq: AtomicU64,
    stats: Mutex<FeedStats>,
}

/// Owns the pool-thread side: everything the per-frame closure touches.
struct Handler {
    shared: Arc<Shared>,
    counters: Arc<SourceCounters>,
    wake: Wake,
    monitor: MonitorInfo,
    reader: Reader,
    out: PathBuf,
    verify: bool,
    last: Vec<u8>,
    published: u64,
    logged: u32,
    last_class: (u8, i64, i64),
    started: std::time::Instant,
    /// `LB_ALLOW_UNSETTLED=1`: publish frames that are still fading in (diagnostics).
    allow_unsettled: bool,
    /// LB1: drop frames whose alpha is below `READY_ALPHA` (the host backdrop's fade-in).
    /// LB2 publishes every frame: a thumbnail mirror has no fade-in, and holes (alpha 0,
    /// where no thumbnail covers the mirror) are reported by the probe log, not dropped.
    require_opaque: bool,
    /// LB4: frames go into the shared GPU ring instead of a CPU buffer.
    ring: Option<Arc<SharedRing>>,
    /// The copy plan of the GPU path for the region it was made for.
    plan: Option<(Region, Vec<CopyOp>)>,
    /// A restart after option B (no first-frame log or dump).
    quiet: bool,
    /// `LB_VERIFY_GPU=1`: check every GPU frame against the CPU reference (`verify_slot`).
    verify_gpu: bool,
}

/// How a window feed treats the frames of its window.
#[derive(Clone, Debug)]
pub struct FeedOptions {
    pub require_opaque: bool,
    /// `MinUpdateInterval` in microseconds; `None` is one refresh period.
    pub min_update_us: Option<i64>,
    /// The glass's wgpu device: frames stay on the GPU (`share.rs`). `None`: CPU readback.
    pub gpu: Option<GpuHandles>,
    /// Restart after option B: do not log the first frames again or dump them.
    pub quiet: bool,
}

impl Handler {
    fn on_frame(&mut self, d3d: &D3d, frame: &FrameView) {
        self.counters.os_frames.fetch_add(1, Ordering::Relaxed);
        self.counters
            .skipped
            .fetch_add(u64::from(frame.skipped_before), Ordering::Relaxed);
        if let Some(ring) = self.ring.clone() {
            self.on_frame_gpu(d3d, frame, &ring);
            return;
        }
        let region = *lock(&self.shared.region);
        let first = self.published == 0;
        let clean = frame.dirty_count == Some(0);
        let probing = self.counters.probe.is_on() || self.counters.ring.is_on();
        {
            let mut s = lock(&self.shared.stats);
            s.os_frames += 1;
            if clean && !first && !self.verify && !probing {
                s.clean += 1;
                return;
            }
            if frame.size != (region.w, region.h) {
                s.size_mismatch += 1;
            }
        }
        let _timer = HandlerTimer::start(&self.shared);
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

        // What DWM drew into the window (the part on the monitor), before any fix-up.
        let valid = valid_rect(region, &self.monitor);
        // The statistics are a pass over the whole frame (slow in a debug build): only the
        // first frames (the log) and the host backdrop's settle gate need them.
        let raw = if self.require_opaque || self.logged < 12 {
            match valid {
                Some(v) => frame_stats(&crop(&bgra, region.w, v)),
                None => frame_stats(&bgra),
            }
        } else {
            FrameStats {
                alpha_min: 255,
                alpha_mean: 255.0,
                luma_mean: 0.0,
                luma_std: 0.0,
                first_rgb: [0; 3],
            }
        };
        // Log the first frames and every frame whose coarse content class changed.
        let class = (raw.alpha_min, (raw.luma_mean * 4.0) as i64, (raw.luma_std * 4.0) as i64);
        if self.logged < 12 && (self.logged < 3 || self.last_class != class) {
            self.logged += 1;
            println!(
                "mirror frame #{} (OS frame {}) raw: {}x{} texture, alpha min {} mean {:.1}, luma mean {:.1} std {:.2}, first pixel rgb {:?}, dirty rects {:?}",
                self.logged,
                lock(&self.shared.stats).os_frames,
                frame.size.0,
                frame.size.1,
                raw.alpha_min,
                raw.alpha_mean,
                raw.luma_mean,
                raw.luma_std,
                raw.first_rgb,
                frame.dirty_count
            );
        }
        self.last_class = class;
        if first {
            self.dump_first(&bgra, region);
        }
        if self.counters.probe.is_on() {
            self.push_probe(frame.time, &bgra, region);
        }

        // DWM fades the host backdrop in after the window is shown (alpha 147 -> 255 over
        // about 60 frames on this machine); a frame that is still partly transparent is
        // darker than the screen. Such frames are not published.
        if self.require_opaque && raw.alpha_min < READY_ALPHA && !self.allow_unsettled {
            lock(&self.shared.stats).unsettled += 1;
            *lock(&self.shared.spare) = bgra;
            return;
        }
        if first {
            let ms = self.started.elapsed().as_millis() as u64;
            lock(&self.shared.stats).settle_ms = Some(ms);
            println!(
                "mirror settled: first frame with alpha >= {READY_ALPHA} after {ms} ms (OS frame {})",
                lock(&self.shared.stats).os_frames
            );
        }
        if let Some(v) = valid {
            fill_off_monitor(&mut bgra, region.w, region.h, v);
        }
        for px in bgra.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        if self.counters.ring.is_on() {
            self.counters.ring.push(frame.time, &bgra);
        }

        if self.verify && !first {
            let same = self.last == bgra;
            let mut s = lock(&self.shared.stats);
            if clean && !same {
                s.dirty_misses += 1;
            }
            if !clean && same {
                s.dirty_false_alarms += 1;
            }
            drop(s);
            if same {
                *lock(&self.shared.spare) = bgra;
                return;
            }
        }
        if self.verify {
            self.last.clear();
            self.last.extend_from_slice(&bgra);
        }

        self.published += 1;
        lock(&self.shared.stats).published += 1;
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

    /// LB4: one frame through the shared GPU ring. No pixel leaves the GPU: the per-frame work is the
    /// D3D11 copies of `share::plan_copies`, one fence signal and the wake-up. The probe log
    /// and the frame ring (tests only) read the slot back afterwards, after the frame is published.
    fn on_frame_gpu(&mut self, d3d: &D3d, frame: &FrameView, ring: &Arc<SharedRing>) {
        let region = *lock(&self.shared.region);
        let first = self.published == 0;
        let clean = frame.dirty_count == Some(0);
        let probing = self.counters.probe.is_on() || self.counters.ring.is_on();
        {
            let mut s = lock(&self.shared.stats);
            s.os_frames += 1;
            if clean && !first && !probing {
                s.clean += 1;
                return;
            }
            if frame.size != (region.w, region.h) {
                s.size_mismatch += 1;
                return;
            }
        }
        let timer = HandlerTimer::start(&self.shared);
        let valid = valid_rect(region, &self.monitor);
        if !matches!(&self.plan, Some((r, _)) if *r == region) {
            let ops = valid.map_or_else(Vec::new, |v| plan_copies(region.w, region.h, v));
            self.plan = Some((region, ops));
        }
        let ops = self.plan.as_ref().map_or(&[][..], |(_, o)| o.as_slice());
        let written = ring.write(&frame.texture, ops, frame.time);
        let copies = ops.len();
        if written.is_some() {
            self.published += 1;
            lock(&self.shared.stats).published += 1;
            self.counters.published.fetch_add(1, Ordering::Relaxed);
            if first {
                let ms = self.started.elapsed().as_millis() as u64;
                lock(&self.shared.stats).settle_ms = Some(ms);
            }
            self.wake.call();
        }
        drop(timer);
        let Some((_, slot)) = written else {
            return;
        };
        if self.verify_gpu {
            self.verify_slot(d3d, frame, ring, slot, region, valid);
        }
        if first && !self.quiet {
            println!(
                "mirror frame #1 (OS frame {}) in GPU ring slot {slot}: {}x{} texture, dirty rects {:?}, {} copies",
                lock(&self.shared.stats).os_frames,
                frame.size.0,
                frame.size.1,
                frame.dirty_count,
                copies
            );
        }
        if !probing {
            return;
        }
        // Tests only: the pixels the glass will copy, read from the shared texture itself.
        let spare = std::mem::take(&mut *lock(&self.shared.spare));
        let rect = LocalRect {
            x: 0,
            y: 0,
            w: region.w,
            h: region.h,
        };
        let slot_texture = ring.slot_texture(slot);
        let Some(mut bgra) = self.reader.read(d3d, &slot_texture, frame.size, rect, spare) else {
            return;
        };
        for px in bgra.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        if self.counters.probe.is_on() {
            self.push_probe(frame.time, &bgra, region);
        }
        if self.counters.ring.is_on() {
            self.counters.ring.push(frame.time, &bgra);
        }
        *lock(&self.shared.spare) = bgra;
    }

    /// `LB_VERIFY_GPU=1`: holds what the GPU copies put into the slot against the CPU reference
    /// (the frame read back, the monitor edge repeated by `fill_off_monitor`): every pixel must
    /// be equal (alpha aside).
    fn verify_slot(
        &mut self,
        d3d: &D3d,
        frame: &FrameView,
        ring: &Arc<SharedRing>,
        slot: usize,
        region: Region,
        valid: Option<(u32, u32, u32, u32)>,
    ) {
        let rect = LocalRect {
            x: 0,
            y: 0,
            w: region.w,
            h: region.h,
        };
        let slot_texture = ring.slot_texture(slot);
        let (Some(mut reference), Some(mut got)) = (
            self.reader.read(d3d, &frame.texture, frame.size, rect, Vec::new()),
            self.reader.read(d3d, &slot_texture, frame.size, rect, Vec::new()),
        ) else {
            return;
        };
        if let Some(v) = valid {
            fill_off_monitor(&mut reference, region.w, region.h, v);
        }
        for px in reference.as_chunks_mut::<4>().0.iter_mut().chain(got.as_chunks_mut::<4>().0) {
            px[3] = 255;
        }
        let mut s = lock(&self.shared.stats);
        s.gpu_verified += 1;
        if reference != got {
            s.gpu_mismatched += 1;
            if s.gpu_mismatched <= 3 {
                let first = reference.iter().zip(&got).position(|(a, b)| a != b).unwrap_or(0) / 4;
                println!(
                    "GPU path MISMATCH in frame {}: first differing pixel x {} y {}",
                    s.gpu_verified,
                    first % region.w as usize,
                    first / region.w as usize
                );
            }
        }
    }

    /// The colours at the probe points of `bgra`, as one probe sample of OS frame time `time`.
    fn push_probe(&self, time: i64, bgra: &[u8], region: Region) {
        let points = self.counters.probe.points();
        let mut alpha_min = 255u8;
        let rgb = points
            .iter()
            .map(|&(x, y)| {
                let i = (y as usize * region.w as usize + x as usize) * 4;
                match bgra.get(i..i + 4) {
                    Some(p) => {
                        alpha_min = alpha_min.min(p[3]);
                        [p[2], p[1], p[0]]
                    }
                    None => [0; 3],
                }
            })
            .collect();
        self.counters.probe.push(ProbeSample {
            time,
            rgb,
            alpha_min,
        });
    }

    fn dump_first(&self, bgra: &[u8], region: Region) {
        let _ = std::fs::create_dir_all(&self.out);
        let colour = self.out.join("mirror-first-frame.bmp");
        let alpha = self.out.join("mirror-first-frame-alpha.bmp");
        let grey: Vec<u8> = bgra
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[3], p[3], p[3], 255])
            .collect();
        for (path, data) in [(colour, bgra.to_vec()), (alpha, grey)] {
            match write_bmp(&path, region.w, region.h, &data) {
                Ok(()) => println!("picture: {}", path.display()),
                Err(e) => println!("could not write {}: {e}", path.display()),
            }
        }
    }
}

/// The part of `region` that lies on `monitor`, in region-local pixels (`x0, y0, x1, y1`).
pub fn valid_rect(region: Region, monitor: &MonitorInfo) -> Option<(u32, u32, u32, u32)> {
    let x0 = (monitor.x - region.x).max(0);
    let y0 = (monitor.y - region.y).max(0);
    let x1 = (monitor.x + monitor.w as i32 - region.x).min(region.w as i32);
    let y1 = (monitor.y + monitor.h as i32 - region.y).min(region.h as i32);
    (x1 > x0 && y1 > y0).then_some((x0 as u32, y0 as u32, x1 as u32, y1 as u32))
}

/// The capture session of one window and its mailbox.
pub struct WindowFeed {
    shared: Arc<Shared>,
    session: Option<CaptureSession>,
    ring: Option<Arc<SharedRing>>,
}

/// Adds the pool thread's CPU cycles of one handled frame to the feed statistics when dropped
/// (so every return path of the handler is counted).
struct HandlerTimer {
    shared: Arc<Shared>,
    start: u64,
}

impl HandlerTimer {
    fn start(shared: &Arc<Shared>) -> Self {
        Self {
            shared: shared.clone(),
            start: current_thread_cycles(),
        }
    }
}

impl Drop for HandlerTimer {
    fn drop(&mut self) {
        let used = current_thread_cycles().saturating_sub(self.start);
        let mut s = lock(&self.shared.stats);
        s.handled += 1;
        s.handler_cycles += used;
        s.handler_max_cycles = s.handler_max_cycles.max(used);
    }
}

impl WindowFeed {
    /// Starts a session on `hwnd`; `region` is what the window covers.
    pub fn start(
        hwnd: isize,
        region: Region,
        monitor: MonitorInfo,
        wake: Wake,
        counters: Arc<SourceCounters>,
        out: PathBuf,
        options: FeedOptions,
    ) -> Result<Self, String> {
        let shared = Arc::new(Shared {
            region: Mutex::new(region),
            slot: Mutex::new(None),
            spare: Mutex::new(Vec::new()),
            seq: AtomicU64::new(0),
            stats: Mutex::new(FeedStats::default()),
        });
        let verify = std::env::var_os("LB_VERIFY_DIRTY").is_some();
        // The GPU path: the capture device must be on the glass's adapter, and the shared ring is
        // made on it before the session starts.
        let (d3d, ring) = match &options.gpu {
            Some(handles) => {
                let luid = handles.adapter_luid()?;
                let d3d = D3d::on_adapter(luid)?;
                let ring = SharedRing::new(handles, &d3d, (region.w, region.h))?;
                if !options.quiet {
                    println!(
                        "GPU path: capture device on adapter LUID {:08X}:{:08X}, {} shared slots of {}x{} BGRA, fences A (capture -> glass) and B (glass -> capture)",
                        luid.HighPart,
                        luid.LowPart,
                        crate::share::SLOTS,
                        region.w,
                        region.h
                    );
                }
                (d3d, Some(ring))
            }
            None => (D3d::new()?, None),
        };
        let mut handler = Handler {
            shared: shared.clone(),
            counters,
            wake,
            monitor,
            reader: Reader::default(),
            out,
            verify,
            last: Vec::new(),
            published: 0,
            logged: if options.quiet { 12 } else { 0 },
            last_class: (0, 0, 0),
            started: std::time::Instant::now(),
            allow_unsettled: std::env::var_os("LB_ALLOW_UNSETTLED").is_some(),
            require_opaque: options.require_opaque,
            ring: ring.clone(),
            plan: None,
            quiet: options.quiet,
            verify_gpu: std::env::var_os("LB_VERIFY_GPU").is_some(),
        };
        let item = item_for_window(hwnd)?;
        let size = item.Size().map_err(|e| format!("item size: {e}"))?;
        if !options.quiet {
            println!(
                "mirror capture item: {}x{} (window {}x{}), verify dirty {verify}",
                size.Width, size.Height, region.w, region.h
            );
        }
        // `MinUpdateInterval`: the source's choice (`FeedOptions`), else one refresh period;
        // `LB_MIN_UPDATE_US` overrides both. LB2 found that a cap equal to the period drops
        // about one frame in five (a frame that arrives a little early is skipped), so the
        // thumbnail mirror asks for 1 ms.
        let period = std::env::var("LB_MIN_UPDATE_US")
            .ok()
            .and_then(|v| v.parse::<i64>().ok())
            .or(options.min_update_us)
            .map_or(10_000_000 / i64::from(monitor.refresh_hz.max(1)), |us| us * 10);
        let session = CaptureSession::start(
            d3d,
            item,
            SessionOptions {
                min_update_100ns: Some(period),
                buffers: 3,
                every_frame: false,
                dirty_report: true,
            },
            move |d3d, frame| handler.on_frame(d3d, frame),
        )?;
        let info = session.info;
        if !options.quiet {
            println!(
                "mirror session: border hidden {}, cursor hidden {}, dirty regions reported {}",
                info.border_hidden, info.cursor_hidden, info.dirty_report
            );
        }
        Ok(Self {
            shared,
            session: Some(session),
            ring,
        })
    }

    pub fn take(&mut self) -> Option<BackdropFrame> {
        if let Some(ring) = &self.ring {
            let frame = ring.take()?;
            let (time, region) = (frame.time, *lock(&self.shared.region));
            return Some(BackdropFrame::gpu(region, frame, time));
        }
        lock(&self.shared.slot).take()
    }

    /// The ring of the GPU path, for the counters printed at stop.
    pub fn ring(&self) -> Option<&Arc<SharedRing>> {
        self.ring.as_ref()
    }

    pub fn recycle(&mut self, bgra: Vec<u8>) {
        *lock(&self.shared.spare) = bgra;
    }

    pub fn stats(&self) -> FeedStats {
        lock(&self.shared.stats).clone()
    }

    /// Stops the session; the frame already parked stays available.
    pub fn stop(&mut self) {
        self.session = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor() -> MonitorInfo {
        MonitorInfo {
            handle: 1,
            x: 0,
            y: 0,
            w: 2560,
            h: 1440,
            refresh_hz: 60,
        }
    }

    #[test]
    fn valid_part_of_a_top_bar_region() {
        // Region 2580x57 at (-10, -10): 10 px stick out left, right and above.
        let r = Region {
            x: -10,
            y: -10,
            w: 2580,
            h: 57,
        };
        assert_eq!(valid_rect(r, &monitor()), Some((10, 10, 2570, 57)));
        // Fully on the monitor: everything is valid.
        let inside = Region {
            x: 100,
            y: 100,
            w: 50,
            h: 20,
        };
        assert_eq!(valid_rect(inside, &monitor()), Some((0, 0, 50, 20)));
        // Fully off the monitor: nothing to repeat.
        let off = Region {
            x: -500,
            y: 0,
            w: 100,
            h: 10,
        };
        assert_eq!(valid_rect(off, &monitor()), None);
    }
}
