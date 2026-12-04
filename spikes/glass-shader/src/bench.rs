//! GPU timing with timestamp queries: 200 measured frames after warm-up, one query range
//! per frame, everything resolved and read back once at the end (so the GPU never idles
//! waiting for a readback between frames).

use crate::{
    blur::{SLOT_HORIZONTAL, SLOT_VERTICAL},
    glass::{GlassRenderer, OutputMode, SLOT_GLASS},
    gpu::{copy_full, Gpu, Rect},
    params::{GlassParams, RefParams},
    reference::ReferenceRenderer,
    render,
};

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

/// Runs `encode` for warm-up + measured frames; returns per-pass µs for each measured
/// frame. `passes` is how many timed passes one frame records (2 query slots each).
fn measure<F>(gpu: &Gpu, passes: u32, mut encode: F) -> Vec<Vec<f64>>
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
        submit(Some((&query_set, frame * stride)));
        if frame % 16 == 15 {
            let _ = gpu.device.poll(wgpu::PollType::Poll);
        }
    }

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
    enc.resolve_query_set(&query_set, 0..count, &resolve, 0);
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

    let ns_per_tick = f64::from(gpu.queue.get_timestamp_period());
    (0..passes)
        .map(|pass| {
            (0..FRAMES)
                .map(|frame| {
                    let i = (frame * stride + pass * 2) as usize;
                    (ticks[i + 1].wrapping_sub(ticks[i])) as f64 * ns_per_tick / 1000.0
                })
                .collect()
        })
        .collect()
}

struct Row {
    label: String,
    blur_h: Option<Stats>,
    blur_v: Option<Stats>,
    glass: Stats,
}

fn bench_final(
    gpu: &Gpu,
    backdrop: &wgpu::Texture,
    centre: [i32; 2],
    params: &GlassParams,
    mode: OutputMode,
    blur_region: Option<Rect>,
    label: &str,
) -> Row {
    let renderer = GlassRenderer::new(gpu, backdrop, centre, params, mode, blur_region);
    let (bw, bh) = (backdrop.width(), backdrop.height());
    let (composite, layer) = match mode {
        OutputMode::Composite => (Some(gpu.target("bench output", bw, bh)), None),
        OutputMode::Layer => (
            None,
            Some(gpu.target("bench layer", renderer.rect.w, renderer.rect.h)),
        ),
    };
    let target = composite.as_ref().or(layer.as_ref()).expect("target");
    let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let has_blur = renderer.blur.is_some();
    let passes = if has_blur { 3 } else { 1 };
    let mut times = measure(gpu, passes, |enc, ts| {
        renderer.update_uniforms(&gpu.queue);
        if let Some(out) = &composite {
            copy_full(enc, backdrop, out);
        }
        renderer.encode(enc, &target_view, ts);
    });
    let glass = stats(&times.pop().expect("glass times"));
    let (blur_h, blur_v) = if has_blur {
        (
            Some(stats(&times[SLOT_HORIZONTAL as usize])),
            Some(stats(&times[SLOT_VERTICAL as usize])),
        )
    } else {
        (None, None)
    };
    debug_assert!(!has_blur || SLOT_GLASS == 2);
    Row {
        label: label.to_string(),
        blur_h,
        blur_v,
        glass,
    }
}

fn bench_reference(gpu: &Gpu, backdrop: &wgpu::Texture, centre: [i32; 2]) -> Row {
    let renderer = ReferenceRenderer::new(gpu, backdrop, centre, &RefParams::default());
    let times = measure(gpu, 1, |enc, ts| renderer.encode(enc, ts));
    Row {
        label: "reference shader (400x160 canvas, no blur)".into(),
        blur_h: None,
        blur_v: None,
        glass: stats(&times[0]),
    }
}

/// Timestamp floor: a render pass that only clears a rect-sized target and draws nothing.
fn bench_floor(gpu: &Gpu, rect: Rect) -> Row {
    let target = gpu.target("floor", rect.w, rect.h);
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let times = measure(gpu, 1, |enc, ts| {
        let _pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("floor"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: crate::gpu::timestamp_writes(ts, 0),
            occlusion_query_set: None,
            multiview_mask: None,
        });
    });
    Row {
        label: "floor: empty pass, clear 408x168 only (no draw)".into(),
        blur_h: None,
        blur_v: None,
        glass: stats(&times[0]),
    }
}

fn cell(s: &Option<Stats>) -> String {
    s.as_ref().map_or("-".into(), |s| {
        format!("{:.1} (min {:.1}, sd {:.1})", s.mean, s.min, s.std)
    })
}

/// Timing table plus half-resolution quality numbers.
pub fn run(gpu: &Gpu, backdrop: &wgpu::Texture, centre: [i32; 2], base: &GlassParams) {
    if !gpu.timestamps {
        println!("TIMESTAMP_QUERY not supported by this adapter: no GPU timings.");
        return;
    }
    let (bw, bh) = (backdrop.width(), backdrop.height());
    let full_screen = Rect {
        x: 0,
        y: 0,
        w: bw,
        h: bh,
    };
    let with = |sigma: f32, half: bool| GlassParams {
        blur_sigma_px: sigma,
        blur_half_res: half,
        ..base.clone()
    };

    let mut rows = vec![
        bench_floor(gpu, base.draw_rect(centre)),
        bench_reference(gpu, backdrop, centre),
        bench_final(
            gpu,
            backdrop,
            centre,
            &with(0.0, false),
            OutputMode::Composite,
            None,
            "glass, sigma 0 (no blur), composite",
        ),
    ];
    for (sigma, half) in [(2.0, false), (2.0, true), (6.0, false), (6.0, true)] {
        rows.push(bench_final(
            gpu,
            backdrop,
            centre,
            &with(sigma, half),
            OutputMode::Composite,
            None,
            &format!(
                "blur rect only, sigma {sigma}, {}, composite",
                if half { "half-res" } else { "full-res" }
            ),
        ));
    }
    rows.push(bench_final(
        gpu,
        backdrop,
        centre,
        &with(2.0, false),
        OutputMode::Layer,
        None,
        "blur rect only, sigma 2, full-res, LAYER (premultiplied)",
    ));
    for (sigma, half) in [(2.0, false), (2.0, true)] {
        rows.push(bench_final(
            gpu,
            backdrop,
            centre,
            &with(sigma, half),
            OutputMode::Composite,
            Some(full_screen),
            &format!(
                "blur WHOLE 1920x1080, sigma {sigma}, {}, composite",
                if half { "half-res" } else { "full-res" }
            ),
        ));
    }

    println!(
        "\n## GPU time per pass, µs, mean over {FRAMES} frames after {WARMUP} warm-up (backdrop {bw}x{bh}, glass 400x160, draw rect {}x{})\n",
        base.draw_rect(centre).w,
        base.draw_rect(centre).h
    );
    println!("| configuration | blur H | blur V | glass pass | blur H+V | all passes |");
    println!("|---|---|---|---|---|---|");
    for r in &rows {
        let blur = r
            .blur_h
            .as_ref()
            .zip(r.blur_v.as_ref())
            .map(|(h, v)| h.mean + v.mean);
        println!(
            "| {} | {} | {} | {:.1} (min {:.1}, sd {:.1}) | {} | {:.1} |",
            r.label,
            cell(&r.blur_h),
            cell(&r.blur_v),
            r.glass.mean,
            r.glass.min,
            r.glass.std,
            blur.map_or("-".into(), |b| format!("{b:.1}")),
            blur.unwrap_or(0.0) + r.glass.mean
        );
    }

    println!(
        "\n## Half-resolution blur quality (glass rect, RGB levels 0-255, vs full-res blur)\n"
    );
    println!("| sigma px | mean abs error | max abs error | PSNR dB |");
    println!("|---|---|---|---|");
    let rect = base.draw_rect(centre);
    for sigma in [1.0f32, 2.0, 3.0, 6.0] {
        let (full, _) = render::composite(gpu, backdrop, centre, &with(sigma, false), None);
        let (half, _) = render::composite(gpu, backdrop, centre, &with(sigma, true), None);
        let d = render::diff_in_rect(&full, &half, bw, rect);
        println!(
            "| {sigma} | {:.2} | {} | {:.1} |",
            d.mean_abs, d.max_abs, d.psnr
        );
    }
    // And what the blur itself changes versus no blur, for scale.
    let (none, _) = render::composite(gpu, backdrop, centre, &with(0.0, false), None);
    let (blurred, _) = render::composite(gpu, backdrop, centre, &with(2.0, false), None);
    let d = render::diff_in_rect(&none, &blurred, bw, rect);
    println!(
        "\nFor scale: sigma 2 full-res vs no blur differs by mean {:.2}, max {} levels, PSNR {:.1} dB.",
        d.mean_abs, d.max_abs, d.psnr
    );
}
