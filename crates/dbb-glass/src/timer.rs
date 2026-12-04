//! GPU pass timing from timestamp queries: [`PassTimer`] gives each timed pass's GPU time,
//! one frame late and without stalling. The caller owns the pass names (it passes them to
//! [`PassTimer::after_submit`]); the timer only knows how many passes a frame has. It measures
//! nothing, and costs nothing, on a device without timestamp queries ([`Gpu::timestamps`]).
//!
//! A frame uses it in four steps: [`begin`](PassTimer::begin) gives the query set to pass to
//! the encode call, [`resolve`](PassTimer::resolve) records the copy, and after the submit
//! [`after_submit`](PassTimer::after_submit) starts the readback. [`latest`](PassTimer::latest)
//! returns the finished frame, which is one frame late. The callback runs when the device is
//! polled.
//!
//! ```no_run
//! use dbb_glass::{wgpu, Gpu, PassTimer, Scene};
//!
//! fn timed_frame(gpu: &Gpu, scene: &Scene, timer: &PassTimer, view: &wgpu::TextureView) {
//!     let passes = scene.passes();
//!     let timestamps = timer.begin(passes.len()); // None while a readback is still pending
//!     let mut encoder = gpu.device.create_command_encoder(&Default::default());
//!     scene.encode_layer(&mut encoder, view, timestamps);
//!     if timestamps.is_some() {
//!         timer.resolve(&mut encoder, passes.len());
//!     }
//!     gpu.queue.submit([encoder.finish()]);
//!     if timestamps.is_some() {
//!         timer.after_submit(passes.iter().map(String::as_str));
//!     }
//! }
//! ```

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

use crate::Gpu;

/// A pass name and its GPU time in microseconds.
pub type PassTime = (Arc<str>, f64);

/// GPU time per pass from timestamp queries, read back one frame late without stalling:
/// while a readback is in flight the next frame just skips timing.
pub struct PassTimer {
    queries: Option<wgpu::QuerySet>,
    resolve: wgpu::Buffer,
    readback: wgpu::Buffer,
    in_flight: Arc<AtomicBool>,
    result: Arc<Mutex<Vec<PassTime>>>,
    /// The pass names of the frames being timed, shared (not copied) with the readback
    /// callback; rebuilt only when the sequence of names changes.
    labels: Mutex<Arc<[Arc<str>]>>,
    period_ns: f32,
}

/// Two timestamps per pass: room for the layers demo's plans (a plan with more than 16
/// passes is not timed).
const MAX_QUERIES: u32 = 32;

impl PassTimer {
    /// A timer on `gpu`; `label` names its query set in GPU debuggers. When the device has
    /// no timestamp queries it times nothing.
    pub fn new(gpu: &Gpu, label: &str) -> Self {
        let queries = gpu.timestamps.then(|| {
            gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some(label),
                ty: wgpu::QueryType::Timestamp,
                count: MAX_QUERIES,
            })
        });
        let size = u64::from(MAX_QUERIES) * 8;
        Self {
            queries,
            resolve: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("timestamp resolve"),
                size,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            readback: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("timestamp readback"),
                size,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            in_flight: Arc::new(AtomicBool::new(false)),
            result: Arc::new(Mutex::new(Vec::new())),
            labels: Mutex::new(Arc::from(Vec::new())),
            period_ns: gpu.queue.get_timestamp_period(),
        }
    }

    /// Timestamp writes for a frame of `passes` timed passes, unless the previous readback is
    /// still pending, the frame has no pass, or it has more passes than there are slots.
    pub fn begin(&self, passes: usize) -> Option<(&wgpu::QuerySet, u32)> {
        if passes == 0
            || passes * 2 > MAX_QUERIES as usize
            || self.in_flight.load(Ordering::Acquire)
        {
            return None;
        }
        self.queries.as_ref().map(|q| (q, 0))
    }

    /// True while a timestamp readback has been started and its callback has not run yet. The
    /// callback runs when the device is polled.
    pub fn is_pending(&self) -> bool {
        self.in_flight.load(Ordering::Acquire)
    }

    /// The shared label list for `names`: the one from the last frame when the names are the
    /// same (the usual case: no allocation), a new one otherwise.
    fn labels_for<'a>(&self, names: impl Iterator<Item = &'a str> + Clone) -> Arc<[Arc<str>]> {
        let mut current = self.labels.lock().unwrap_or_else(|p| p.into_inner());
        let same = current.len() == names.clone().count()
            && current.iter().zip(names.clone()).all(|(a, b)| &**a == b);
        if !same {
            *current = names.map(Arc::from).collect();
        }
        current.clone()
    }

    /// After the passes: resolve and copy the timestamps of `passes` passes.
    pub fn resolve(&self, encoder: &mut wgpu::CommandEncoder, passes: usize) {
        let Some(queries) = &self.queries else {
            return;
        };
        let count = (passes as u32 * 2).min(MAX_QUERIES);
        encoder.resolve_query_set(queries, 0..count, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.readback, 0, u64::from(count) * 8);
    }

    /// After `submit`: start reading the copy back; the result shows up in `latest`. `names`
    /// are the names of the timed passes, in slot order (one per pass given to `begin`); the
    /// iterator is cloned, never collected, so a frame with the same names allocates nothing.
    pub fn after_submit<'a>(&self, names: impl Iterator<Item = &'a str> + Clone) {
        // No pass, nothing to read (and an empty buffer slice must not be mapped).
        if self.queries.is_none() || names.clone().next().is_none() {
            return;
        }
        self.in_flight.store(true, Ordering::Release);
        let readback = self.readback.clone();
        let in_flight = self.in_flight.clone();
        let result = self.result.clone();
        let labels = self.labels_for(names);
        let period = f64::from(self.period_ns);
        let bytes = (labels.len() * 16) as u64;
        self.readback
            .slice(0..bytes)
            .map_async(wgpu::MapMode::Read, move |status| {
                if status.is_ok() {
                    if let Ok(view) = readback.slice(0..bytes).get_mapped_range() {
                        let mut times = result.lock().unwrap_or_else(|p| p.into_inner());
                        times.clear();
                        // Two 8-byte timestamps per pass: start, end.
                        for (name, pair) in labels.iter().zip(view.as_chunks::<16>().0.iter()) {
                            let (start, end) = pair.split_at(8);
                            let start = u64::from_le_bytes(start.try_into().unwrap_or([0; 8]));
                            let end = u64::from_le_bytes(end.try_into().unwrap_or([0; 8]));
                            let dt = end.saturating_sub(start);
                            times.push((name.clone(), dt as f64 * period / 1000.0));
                        }
                    }
                    readback.unmap();
                }
                in_flight.store(false, Ordering::Release);
            });
    }

    /// Per-pass GPU microseconds of the last timed frame.
    pub fn latest(&self) -> Vec<PassTime> {
        self.result
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}
