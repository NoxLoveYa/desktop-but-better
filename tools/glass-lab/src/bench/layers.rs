//! The layer rows L1 to L5 of the timing table (`--bench --layers`).

use super::{
    measure_timed,
    single::{bench_final, Row},
    stats, Stats, FRAMES, WARMUP,
};
use crate::layers_demo::{self, Dock, Layout, BUTTON_Z};
use dbb_glass::{gpu::copy_full, GlassParams, Gpu, LayerPipelines, OutputMode};

/// L1 (one glass as a scene) must match the single-glass row within this many µs, the noise
/// floor of the README.
const L1_TOLERANCE_US: f64 = 0.2;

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
    let fail = |e: dbb_glass::SceneError| format!("{id}: {e}");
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
    let scenes = layer_scenes();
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

    print_layer_table(&rows, backdrop, base, centre);
    let failed = check_l1(&rows, &reference);
    Ok(failed)
}

/// The scenes of rows L1 to L5 and the modes each is timed in (`true` is composite).
fn layer_scenes() -> [(&'static str, &'static str, Layout, &'static [bool]); 5] {
    let dock = |f: fn(Dock) -> Dock| Layout::Dock(f(Dock::DEMO));
    [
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
    ]
}

fn print_layer_table(
    rows: &[SceneRow],
    backdrop: &wgpu::Texture,
    base: &GlassParams,
    centre: [i32; 2],
) {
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
    for r in rows {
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
}

/// Compares L1 with the single-glass rows. Returns the number of failed rows.
fn check_l1(rows: &[SceneRow], reference: &[(OutputMode, Row)]) -> usize {
    println!("\nL1 against GlassRenderer at the same look (sum of passes, µs):\n");
    let mut failed = 0;
    for (mode, row) in reference {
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
    failed
}
