//! GPU timing with timestamp queries: 200 measured frames after warm-up, one query range
//! per frame, everything resolved and read back once at the end (so the GPU never idles
//! waiting for a readback between frames).

mod cpu;
mod layers;
mod single;

pub use layers::run_layers;
pub use single::run;

use dbb_glass::Gpu;
pub const FRAMES: u32 = 200;
pub const WARMUP: u32 = 100;

pub struct Stats {
    pub mean: f64,
    pub min: f64,
    pub std: f64,
}

fn stats(values: &[f64]) -> Stats {
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    let var = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n;
    Stats {
        mean,
        min: values.iter().copied().fold(f64::INFINITY, f64::min),
        std: var.sqrt(),
    }
}

/// Timestamp results of the measured frames, in µs.
struct Timings {
    /// Per pass, then per frame.
    passes: Vec<Vec<f64>>,
    /// Per frame: first pass begin to last pass end (copies between passes included).
    span: Vec<f64>,
}

/// Runs `encode` for warm-up + measured frames; returns per-pass µs for each measured
/// frame. `passes` is how many timed passes one frame records (2 query slots each).
fn measure<F>(gpu: &Gpu, passes: u32, encode: F) -> Vec<Vec<f64>>
where
    F: FnMut(&mut wgpu::CommandEncoder, Option<(&wgpu::QuerySet, u32)>),
{
    measure_timed(gpu, passes, encode).passes
}

fn measure_timed<F>(gpu: &Gpu, passes: u32, mut encode: F) -> Timings
where
    F: FnMut(&mut wgpu::CommandEncoder, Option<(&wgpu::QuerySet, u32)>),
{
    let stride = passes * 2;
    let count = FRAMES * stride;
    let query_set = gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
        label: Some("timestamps"),
        ty: wgpu::QueryType::Timestamp,
        count,
    });

    submit_frames(gpu, &query_set, stride, &mut encode);
    let ticks = read_ticks(gpu, &query_set, count);
    timings_of(gpu, &ticks, passes, stride)
}

/// What a bench passes to record one frame: the encoder and the timestamp query set with its first slot.
type EncodeFn<'a> = dyn FnMut(&mut wgpu::CommandEncoder, Option<(&wgpu::QuerySet, u32)>) + 'a;

/// Runs the warm-up frames untimed, then the measured frames writing timestamps at
/// `frame * stride`.
fn submit_frames(gpu: &Gpu, query_set: &wgpu::QuerySet, stride: u32, encode: &mut EncodeFn) {
    let mut submit = |ts: Option<(&wgpu::QuerySet, u32)>| {
        let mut enc = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encode(&mut enc, ts);
        gpu.queue.submit([enc.finish()]);
    };
    for frame in 0..WARMUP {
        submit(None);
        if frame % 16 == 15 {
            let _ = gpu.device.poll(wgpu::PollType::Poll);
        }
    }
    gpu.wait();
    for frame in 0..FRAMES {
        submit(Some((query_set, frame * stride)));
        if frame % 16 == 15 {
            let _ = gpu.device.poll(wgpu::PollType::Poll);
        }
    }
}

/// Resolves the `count` timestamps of `query_set` and reads them back.
fn read_ticks(gpu: &Gpu, query_set: &wgpu::QuerySet, count: u32) -> Vec<u64> {
    let bytes = u64::from(count) * 8;
    let resolve = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("resolve"),
        size: bytes,
        usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("timestamp readback"),
        size: bytes,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    enc.resolve_query_set(query_set, 0..count, &resolve, 0);
    enc.copy_buffer_to_buffer(&resolve, 0, &readback, 0, bytes);
    gpu.queue.submit([enc.finish()]);
    readback.slice(..).map_async(wgpu::MapMode::Read, |r| {
        r.expect("map timestamps");
    });
    gpu.wait();

    let mapped = readback
        .slice(..)
        .get_mapped_range()
        .expect("mapped range of timestamp buffer");
    let ticks: Vec<u64> = mapped
        .as_chunks::<8>()
        .0
        .iter()
        .map(|c| u64::from_le_bytes(*c))
        .collect();
    drop(mapped);
    readback.unmap();
    ticks
}

/// Per-pass and per-frame times, in µs, from the raw ticks.
fn timings_of(gpu: &Gpu, ticks: &[u64], passes: u32, stride: u32) -> Timings {
    let ns_per_tick = f64::from(gpu.queue.get_timestamp_period());
    let micros =
        |from: usize, to: usize| ticks[to].wrapping_sub(ticks[from]) as f64 * ns_per_tick / 1000.0;
    Timings {
        passes: (0..passes)
            .map(|pass| {
                (0..FRAMES)
                    .map(|frame| {
                        let i = (frame * stride + pass * 2) as usize;
                        micros(i, i + 1)
                    })
                    .collect()
            })
            .collect(),
        span: (0..FRAMES)
            .map(|frame| {
                let first = (frame * stride) as usize;
                micros(first, first + stride as usize - 1)
            })
            .collect(),
    }
}
