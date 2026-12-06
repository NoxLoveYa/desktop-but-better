//! The writes of one frame: through the shared GPU ring (and the tap's read-back of the slot) or through CPU memory.

use std::sync::{atomic::Ordering, Arc};

use super::Handler;
use crate::backdrop::{
    capture::{lock, D3d, FrameView, LocalRect},
    frame::BackdropFrame,
    geometry::{valid_rect, Region},
    share::{fill_off_monitor, plan_copies, SharedRing, Written},
    tap::TapFrame,
};

impl Handler {
    /// One frame through the shared GPU ring. No pixel leaves the GPU: the per-frame work is the
    /// D3D11 copies of [`plan_copies`], one fence signal and the wake-up. A tap reads the slot back
    /// afterwards, once the frame is published.
    ///
    /// `Some(until)` when the ring had no slot: the frame is dropped, to be written again once fence B has reached `until`.
    pub(super) fn on_frame_gpu(
        &mut self,
        d3d: &D3d,
        frame: &FrameView,
        ring: &Arc<SharedRing>,
        epoch: u64,
        region: Region,
    ) -> Option<u64> {
        if !matches!(&self.plan, Some((r, _)) if *r == region) {
            let ops = valid_rect(region, &self.monitor)
                .map_or_else(Vec::new, |v| plan_copies(region.w, region.h, v));
            self.plan = Some((region, ops));
        }
        let ops = self.plan.as_ref().map_or(&[][..], |(_, o)| o.as_slice());
        let slot = match ring.write(&frame.texture, ops, frame.time, region, epoch) {
            Written::Slot { slot, .. } => slot,
            Written::NoSlot { until } => return until,
            Written::Lost => return None,
        };
        self.published += 1;
        self.counters.published.fetch_add(1, Ordering::Relaxed);
        self.wake.call();
        if self.tapping() {
            self.tap_gpu_slot(d3d, frame, ring, slot, region);
        }
        None
    }

    /// Reads the slot a frame was just copied into and hands it to the tap.
    fn tap_gpu_slot(
        &mut self,
        d3d: &D3d,
        frame: &FrameView,
        ring: &SharedRing,
        slot: usize,
        region: Region,
    ) {
        let spare = std::mem::take(&mut *lock(&self.shared.spare));
        let rect = LocalRect {
            x: 0,
            y: 0,
            w: region.w,
            h: region.h,
        };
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
            tap.frame(&TapFrame {
                time,
                region,
                valid: valid_rect(region, &self.monitor),
                gpu,
                bgra,
            });
        }
    }

    /// One frame through CPU memory.
    pub(super) fn on_frame_cpu(&mut self, d3d: &D3d, frame: &FrameView, region: Region) {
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
