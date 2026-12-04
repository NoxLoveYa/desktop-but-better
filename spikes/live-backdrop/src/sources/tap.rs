//! The harness's [`FrameTap`]: the probe log and the frame ring the tests read.
//!
//! The library publishes only frames whose content changed and never reads a GPU frame on the CPU.
//! The tests want more: the colour at a few points of **every** frame the compositor made, and the
//! last few whole frames to compare with a clean screen grab of the same instant. [`Taps`] asks the
//! source for the pixels while one of them is on.

use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Mutex,
    },
};

use dbb_win::backdrop::{share::fill_off_monitor, FrameTap, TapFrame};

/// A pixel of the source's region, in region-local pixels, read from every OS frame.
pub type ProbePoint = (u32, u32);

/// The colours at the probe points of one OS frame.
#[derive(Clone, Debug)]
pub struct ProbeSample {
    /// `SystemRelativeTime` of the OS frame, 100 ns, the clock of `qpc_100ns`.
    pub time: i64,
    pub rgb: Vec<[u8; 3]>,
    /// Smallest alpha at the probe points (what DWM drew into the window: 255 where a
    /// thumbnail covers, 0 where nothing does; always 255 on the GPU path).
    pub alpha_min: u8,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// A test asks the source to record, for every frame the OS delivers (not only the ones the
/// harness takes), the colour at a few points.
#[derive(Debug, Default)]
pub struct ProbeLog {
    on: AtomicBool,
    points: Mutex<Vec<ProbePoint>>,
    samples: Mutex<Vec<ProbeSample>>,
}

impl ProbeLog {
    pub fn start(&self, points: Vec<ProbePoint>) {
        *lock(&self.points) = points;
        lock(&self.samples).clear();
        self.on.store(true, Ordering::SeqCst);
    }

    /// Stops recording and returns the samples.
    pub fn finish(&self) -> Vec<ProbeSample> {
        self.on.store(false, Ordering::SeqCst);
        std::mem::take(&mut *lock(&self.samples))
    }

    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    fn record(&self, frame: &TapFrame<'_>) {
        let mut alpha_min = 255u8;
        let rgb = lock(&self.points)
            .iter()
            .map(|&(x, y)| {
                let i = (y as usize * frame.region.w as usize + x as usize) * 4;
                match frame.bgra.get(i..i + 4) {
                    Some(p) => {
                        // The GPU path's slot has no alpha of DWM's to tell.
                        if !frame.gpu {
                            alpha_min = alpha_min.min(p[3]);
                        }
                        [p[2], p[1], p[0]]
                    }
                    None => [0; 3],
                }
            })
            .collect();
        lock(&self.samples).push(ProbeSample {
            time: frame.time,
            rgb,
            alpha_min,
        });
    }
}

/// The last few frames the OS delivered, in full, with their capture times (tests only): the
/// fidelity tests compare the clean monitor grab with the mirror frame of the *same* compositor
/// frame, so live content behind the glass does not count as a difference.
#[derive(Debug, Default)]
pub struct FrameRing {
    on: AtomicBool,
    /// How many frames to keep (0: `RING_LEN`).
    capacity: AtomicUsize,
    frames: Mutex<VecDeque<(i64, Vec<u8>)>>,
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
        lock(&self.frames).clear();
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
        let mut frames = lock(&self.frames);
        while frames.len() >= capacity {
            frames.pop_front();
        }
        frames.push_back((time, bgra.to_vec()));
    }

    /// Every kept frame with its capture time, oldest first, emptying the ring.
    pub fn drain(&self) -> Vec<(i64, Vec<u8>)> {
        lock(&self.frames).drain(..).collect()
    }

    /// Stops keeping frames (the kept ones stay).
    pub fn stop(&self) {
        self.on.store(false, Ordering::SeqCst);
    }

    /// The frame whose capture time is closest to `time`, and how far from it (100 ns).
    pub fn closest(&self, time: i64) -> Option<(Vec<u8>, i64)> {
        let frames = lock(&self.frames);
        frames
            .iter()
            .min_by_key(|(t, _)| (t - time).abs())
            .map(|(t, f)| (f.clone(), t - time))
    }

    /// The capture time of a kept frame whose colours equal `bgra`, pixel for pixel (alpha ignored).
    pub fn find_equal(&self, bgra: &[u8]) -> Option<i64> {
        let frames = lock(&self.frames);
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
        let frames = lock(&self.frames);
        frames
            .iter()
            .filter(|(t, _)| (t - time).abs() <= span)
            .map(|(t, f)| (t - time, f.clone()))
            .collect()
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        lock(&self.frames).len()
    }

    /// Keeps `frame` as the source publishes it: the monitor's edge repeated over the part of the
    /// region off the monitor, alpha 255.
    fn record(&self, frame: &TapFrame<'_>) {
        let mut bgra = frame.bgra.to_vec();
        if let (false, Some(valid)) = (frame.gpu, frame.valid) {
            fill_off_monitor(&mut bgra, frame.region.w, frame.region.h, valid);
        }
        for px in bgra.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        self.push(frame.time, &bgra);
    }
}

/// What the tests listen to: a probe log and a frame ring, both off until a test starts them.
#[derive(Debug, Default)]
pub struct Taps {
    pub probe: ProbeLog,
    pub ring: FrameRing,
}

impl FrameTap for Taps {
    fn wants_pixels(&self) -> bool {
        self.probe.is_on() || self.ring.is_on()
    }

    fn frame(&self, frame: &TapFrame<'_>) {
        if self.probe.is_on() {
            self.probe.record(frame);
        }
        if self.ring.is_on() {
            self.ring.record(frame);
        }
    }
}

#[cfg(test)]
mod tests {
    use dbb_win::backdrop::Region;

    use super::*;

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

    fn frame(bgra: &[u8], gpu: bool) -> TapFrame<'_> {
        TapFrame {
            time: 5,
            region: Region { x: 0, y: 0, w: 2, h: 1 },
            valid: Some((1, 0, 2, 1)),
            gpu,
            bgra,
        }
    }

    #[test]
    fn the_probe_log_records_colours_and_the_smallest_alpha_only_while_on() {
        let taps = Taps::default();
        assert!(!taps.wants_pixels());
        let pixels = [1u8, 2, 3, 0, 4, 5, 6, 255];
        taps.probe.start(vec![(0, 0), (1, 0)]);
        assert!(taps.wants_pixels() && taps.probe.is_on());
        taps.frame(&frame(&pixels, false));
        // The GPU path has no DWM alpha to tell: it counts as 255.
        taps.frame(&frame(&pixels, true));
        let got = taps.probe.finish();
        assert!(!taps.probe.is_on() && taps.probe.finish().is_empty());
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].rgb.clone(), got[0].alpha_min), (vec![[3, 2, 1], [6, 5, 4]], 0));
        assert_eq!(got[1].alpha_min, 255);
    }

    #[test]
    fn the_ring_keeps_the_frame_as_published() {
        let taps = Taps::default();
        taps.ring.start();
        // The first pixel is off the monitor: it repeats the edge pixel next to it, alpha 255.
        taps.frame(&frame(&[9, 9, 9, 0, 4, 5, 6, 77], false));
        let (kept, dt) = taps.ring.closest(5).unwrap();
        assert_eq!(dt, 0);
        assert_eq!(kept, vec![4, 5, 6, 255, 4, 5, 6, 255]);
        // A GPU slot already has the edge: only alpha is forced.
        taps.ring.start();
        taps.frame(&frame(&[9, 9, 9, 0, 4, 5, 6, 77], true));
        assert_eq!(taps.ring.closest(5).unwrap().0, vec![9, 9, 9, 255, 4, 5, 6, 255]);
    }
}
