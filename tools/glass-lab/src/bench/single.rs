//! The single-glass rows of the timing table, and the half-resolution quality numbers.

use super::{measure, stats, Stats, FRAMES, WARMUP};
use crate::render;
use dbb_glass::{
    blur::{SLOT_HORIZONTAL, SLOT_VERTICAL},
    gpu::copy_full,
    reference::ReferenceRenderer,
    renderer::SLOT_GLASS,
    GlassParams, GlassRenderer, Gpu, OutputMode, Rect, RefParams,
};
pub(super) struct Row {
    label: String,
    pub(super) blur_h: Option<Stats>,
    pub(super) blur_v: Option<Stats>,
    pub(super) glass: Stats,
}

pub(super) fn bench_final(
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
            timestamp_writes: dbb_glass::gpu::timestamp_writes(ts, 0),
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
    super::cpu::run(gpu, backdrop, base);
    if !gpu.timestamps {
        println!("TIMESTAMP_QUERY not supported by this adapter: no GPU timings.");
        return;
    }
    let rows = timing_rows(gpu, backdrop, centre, base);
    print_timing_table(&rows, backdrop, centre, base);
    print_half_res_quality(gpu, backdrop, centre, base);
}

/// One timed row per configuration of the table.
fn timing_rows(
    gpu: &Gpu,
    backdrop: &wgpu::Texture,
    centre: [i32; 2],
    base: &GlassParams,
) -> Vec<Row> {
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
    blur_rows(gpu, backdrop, centre, base, &mut rows);
    rows
}

/// The rows with a blur pinned to a sigma, rect only and over the whole backdrop.
fn blur_rows(
    gpu: &Gpu,
    backdrop: &wgpu::Texture,
    centre: [i32; 2],
    base: &GlassParams,
    rows: &mut Vec<Row>,
) {
    let (bw, bh) = (backdrop.width(), backdrop.height());
    let full_screen = Rect {
        x: 0,
        y: 0,
        w: bw,
        h: bh,
    };
    // Blur pinned to a sigma and a full / half resolution, whatever Appearance says.
    let with = |sigma: f32, half: bool| base.clone().with_blur(sigma, if half { 2 } else { 1 });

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
}

fn print_timing_table(
    rows: &[Row],
    backdrop: &wgpu::Texture,
    centre: [i32; 2],
    base: &GlassParams,
) {
    let (bw, bh) = (backdrop.width(), backdrop.height());
    println!(
        "\n## GPU time per pass, µs, mean over {FRAMES} frames after {WARMUP} warm-up (backdrop {bw}x{bh}, glass 400x160, draw rect {}x{})\n",
        base.draw_rect(centre).w,
        base.draw_rect(centre).h
    );
    println!("| configuration | blur H | blur V | glass pass | blur H+V | all passes |");
    println!("|---|---|---|---|---|---|");
    for r in rows {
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
}

fn print_half_res_quality(
    gpu: &Gpu,
    backdrop: &wgpu::Texture,
    centre: [i32; 2],
    base: &GlassParams,
) {
    let bw = backdrop.width();
    // Blur pinned to a sigma and a full / half resolution, whatever Appearance says.
    let with = |sigma: f32, half: bool| base.clone().with_blur(sigma, if half { 2 } else { 1 });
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
