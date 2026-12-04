//! GPU timing with timestamp queries: 200 measured frames after warm-up, one query range
//! per frame, everything resolved and read back once at the end (so the GPU never idles
//! waiting for a readback between frames).

use crate::{
    blur::{SLOT_HORIZONTAL, SLOT_VERTICAL},
    glass::{GlassRenderer, OutputMode, SLOT_GLASS},
    gpu::{copy_full, Gpu, Rect},
    layers::LayerPipelines,
    layers_demo::{self, Dock, Layout, BUTTON_Z},
    params::{GlassParams, RefParams},
    reference::ReferenceRenderer,
    render,
};

pub const FRAMES: u32 = 200;
pub const WARMUP: u32 = 100;
/// L1 (one glass as a scene) must match the single-glass row within this many µs, the noise
/// floor of the README.
const L1_TOLERANCE_US: f64 = 0.2;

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
        label: format!(
            "floor: empty pass, clear {}x{} only (no draw)",
            rect.w, rect.h
        ),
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
    // Blur pinned to a sigma and a full / half resolution, whatever Appearance says.
    let with = |sigma: f32, half: bool| base.clone().with_blur(sigma, if half { 2 } else { 1 });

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
    // The look at the three Appearance positions, blur as resolved (the product's setting).
    for appearance in [0.0f32, 0.5, 1.0] {
        let params = GlassParams {
            appearance,
            ..base.clone()
        };
        let r = params.resolve();
        rows.push(bench_final(
            gpu,
            backdrop,
            centre,
            &params,
            OutputMode::Composite,
            None,
            &format!(
                "appearance {appearance}: sigma {:.1}, decimation {} (chain: sigma {:.1}, 1/{}), rect only, composite",
                r.sigma_px,
                r.decimation,
                r.chain_sigma_px(),
                r.decimation
            ),
        ));
    }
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

// ---------------------------------------------------------------------------------------
// Layer scenes (`--bench --layers`, rows L1 to L5 of docs/glass-layers.md)
// ---------------------------------------------------------------------------------------

/// One row of the layer table: the timed passes of a scene, in encode order.
struct SceneRow {
    id: &'static str,
    scene: &'static str,
    mode: &'static str,
    labels: Vec<String>,
    means: Vec<f64>,
    span: Stats,
}

impl SceneRow {
    /// Sum of the pass means.
    fn sum(&self) -> f64 {
        self.means.iter().sum()
    }
}

/// Times one scene: `prepare` once, then the same warm-up and measured frames as every other
/// row. Composite frames start with the backdrop copy, which is not timed.
#[allow(clippy::too_many_arguments)]
fn bench_scene(
    gpu: &Gpu,
    pipelines: &LayerPipelines,
    backdrop: &wgpu::Texture,
    params: &GlassParams,
    id: &'static str,
    scene_name: &'static str,
    layout: Layout,
    composite: bool,
) -> Result<SceneRow, String> {
    let fail = |e: crate::layers::SceneError| format!("{id}: {e}");
    let (labels, timings) = if composite {
        let (mut scene, _, target) =
            layers_demo::composite_scene(gpu, pipelines, backdrop, layout, params).map_err(fail)?;
        scene.prepare(gpu).map_err(fail)?;
        let labels = scene.passes().to_vec();
        let timings = measure_timed(gpu, labels.len() as u32, |enc, ts| {
            copy_full(enc, backdrop, &target);
            scene.encode_composite(enc, ts);
        });
        (labels, timings)
    } else {
        let (mut scene, placed) =
            layers_demo::layer_scene(gpu, pipelines, backdrop, layout, params).map_err(fail)?;
        scene.prepare(gpu).map_err(fail)?;
        let labels = scene.passes().to_vec();
        let target = gpu.target("bench layer", placed.window.w, placed.window.h);
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let timings = measure_timed(gpu, labels.len() as u32, |enc, ts| {
            scene.encode_layer(enc, &view, ts);
        });
        (labels, timings)
    };
    Ok(SceneRow {
        id,
        scene: scene_name,
        mode: if composite { "composite" } else { "layer" },
        means: timings.passes.iter().map(|p| stats(p).mean).collect(),
        span: stats(&timings.span),
        labels,
    })
}

/// Rows L1 to L5 of the design doc, at the look the caller passed (the product look by
/// default). Prints the table and the L1 check; returns the number of failed checks.
pub fn run_layers(
    gpu: &Gpu,
    backdrop: &wgpu::Texture,
    base: &GlassParams,
) -> Result<usize, String> {
    if !gpu.timestamps {
        println!("TIMESTAMP_QUERY not supported by this adapter: no layer timings.");
        return Ok(0);
    }
    let pipelines = LayerPipelines::new(&gpu.device, &gpu.queue);
    let centre = layers_demo::centre_of([backdrop.width(), backdrop.height()]);
    let dock = |f: fn(Dock) -> Dock| Layout::Dock(f(Dock::DEMO));
    let scenes: [(&str, &str, Layout, &[bool]); 5] = [
        (
            "L1",
            "one glass",
            Layout::Dock(Dock::GLASS_ONLY),
            &[true, false],
        ),
        (
            "L2",
            "panel + 5 icons + label above",
            dock(|d| Dock {
                label_z: Some(10),
                ..d
            }),
            &[false],
        ),
        (
            "L3",
            "L2 + glass button above the icons",
            dock(|d| Dock {
                label_z: Some(10),
                button_z: Some(BUTTON_Z),
                ..d
            }),
            &[false, true],
        ),
        (
            "L4",
            "icons under the panel + button",
            dock(|d| Dock {
                icons_z: -10,
                label_z: Some(10),
                button_z: Some(BUTTON_Z),
                ..d
            }),
            &[false],
        ),
        (
            "L5",
            "panel + 32 quads above",
            dock(|d| Dock {
                icons: 0,
                label_z: None,
                extra_quads: 32,
                ..d
            }),
            &[false],
        ),
    ];
    let mut rows = Vec::new();
    for (id, name, layout, modes) in scenes {
        for &composite in modes {
            rows.push(bench_scene(
                gpu, &pipelines, backdrop, base, id, name, layout, composite,
            )?);
        }
    }
    // The same look through GlassRenderer, for the L1 comparison.
    let single = |mode| bench_final(gpu, backdrop, centre, base, mode, None, "single glass");
    let reference = [
        (OutputMode::Composite, single(OutputMode::Composite)),
        (OutputMode::Layer, single(OutputMode::Layer)),
    ];

    let rect = base.draw_rect(centre);
    println!(
        "\n## Layer scenes, GPU µs, mean over {FRAMES} frames after {WARMUP} warm-up (backdrop {}x{}, panel 400x160, draw rect {}x{}, button 112x56)\n",
        backdrop.width(),
        backdrop.height(),
        rect.w,
        rect.h
    );
    println!("| row | scene | mode | passes | sum of passes | frame span | per pass |");
    println!("|---|---|---|---|---|---|---|");
    for r in &rows {
        let per_pass = r
            .labels
            .iter()
            .zip(&r.means)
            .map(|(label, mean)| format!("{label} {mean:.1}"))
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "| {} | {} | {} | {} | {:.1} | {:.1} (min {:.1}, sd {:.1}) | {per_pass} |",
            r.id,
            r.scene,
            r.mode,
            r.labels.len(),
            r.sum(),
            r.span.mean,
            r.span.min,
            r.span.std
        );
    }

    println!("\nL1 against GlassRenderer at the same look (sum of passes, µs):\n");
    let mut failed = 0;
    for (mode, row) in &reference {
        let composite = matches!(mode, OutputMode::Composite);
        let blur = row
            .blur_h
            .as_ref()
            .zip(row.blur_v.as_ref())
            .map(|(h, v)| h.mean + v.mean);
        let single = blur.unwrap_or(0.0) + row.glass.mean;
        let Some(l1) = rows
            .iter()
            .find(|r| r.id == "L1" && (r.mode == "composite") == composite)
        else {
            continue;
        };
        let delta = l1.sum() - single;
        let ok = delta.abs() <= L1_TOLERANCE_US;
        failed += usize::from(!ok);
        println!(
            "- {}: scene {:.1}, GlassRenderer {:.1}, delta {:+.2} (limit {L1_TOLERANCE_US}) {}",
            l1.mode,
            l1.sum(),
            single,
            delta,
            if ok { "PASS" } else { "FAIL" }
        );
    }
    Ok(failed)
}
