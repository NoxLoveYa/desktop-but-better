//! GPU cost per pass of the shell's scenes at the owner's sizes and look (docs/gpu-pass.md). Run on purpose:
//! `cargo test -p dbb-shell --lib gpu_cost -- --ignored --nocapture`. Prints a table; asserts only that nothing broke.

use super::*;
use dbb_glass::PassTimer;

/// The owner's look (settings.json: appearance 1, blur 1.08, refraction 1.05, edge_dark 1, opacity 1), light scheme.
pub(super) fn owner_look() -> Look {
    Look {
        appearance: 1.0,
        scheme: 1.0,
        opacity: 1.0,
        edge_dark: 1.0,
        blur: 1.08,
        refraction: 1.05,
        ..Look::default()
    }
}

/// One piece of a scene: rectangle, radius, flat panel, bounds (the widest the piece gets).
pub(super) struct P {
    pub(super) rect: RectF,
    pub(super) radius: f32,
    pub(super) flat: bool,
    pub(super) bounds: Option<RectF>,
}

pub(super) fn at(x: f32, y: f32, w: f32, h: f32) -> RectF {
    RectF { x, y, w, h }
}

/// How far the backdrop must reach beyond the window for `pieces`, in whole `step` pixels: what the source grows the
/// window by (`refraction::grow_for` and the 32 px buckets of `hold::bucket_grow`).
pub(super) fn grow_of(look: &Look, pieces: &[P], step: u32) -> u32 {
    let reach = pieces
        .iter()
        .map(|p| {
            let big = p.bounds.unwrap_or(p.rect);
            let base = crate::glass_window::look::base_params(look, [big.w, big.h], p.radius, 96);
            let base = if p.flat {
                crate::glass_window::look::flatten(base)
            } else {
                base
            };
            let r = base.resolve();
            r.margin + r.blur_reach_px()
        })
        .max()
        .unwrap_or(0);
    reach.div_ceil(step) * step
}

/// What a scene costs on the GPU: mean microseconds per pass over `frames` frames, and the copy of a backdrop frame.
struct Cost {
    name: String,
    window: [u32; 2],
    canvas: [u32; 2],
    passes: Vec<(String, String, f64)>,
    copy_us: f64,
}

fn measure(name: &str, window: [u32; 2], pieces: &[P], step: u32, frames: u32) -> Option<Cost> {
    let look = owner_look();
    let grow = grow_of(&look, pieces, step);
    let mut rig = rig_sized(window, Some(grow))?;
    rig.look = look;
    for (i, p) in pieces.iter().enumerate() {
        rig.content.set_piece(i, p.rect, p.radius);
        rig.content.set_piece_flat(i, p.flat);
        rig.content.set_piece_bounds(i, p.bounds);
        rig.content.set_piece_reads_backdrop(i, true);
    }
    assert!(rig.owed(), "{name}: a frame is owed");
    let labels = rig.scene.passes().to_vec();
    let sizes = rig.scene.pass_sizes();
    let timer = PassTimer::new(&rig.gpu, "bench");
    let target = rig.gpu.target("bench layer", window[0], window[1]);
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let mut sums = vec![0.0f64; labels.len()];
    let mut timed = 0u32;
    for frame in 0..frames + 10 {
        let ts = timer.begin(labels.len());
        let mut enc = rig
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        rig.scene.encode_layer(&mut enc, &view, ts);
        if ts.is_some() {
            timer.resolve(&mut enc, labels.len());
        }
        rig.gpu.queue.submit([enc.finish()]);
        if ts.is_some() {
            timer.after_submit(labels.iter().map(String::as_str));
        }
        rig.gpu.wait();
        // The first frames are warm-up (clocks ramp, caches fill).
        if frame >= 10 && ts.is_some() {
            for (sum, (_, us)) in sums.iter_mut().zip(timer.latest()) {
                *sum += us;
            }
            timed += 1;
        }
    }
    let copy_us = copy_cost(&rig);
    let passes = labels
        .into_iter()
        .zip(sizes)
        .zip(sums)
        .map(|((l, s), sum)| (l, s, sum / f64::from(timed.max(1))))
        .collect();
    Some(Cost {
        name: name.to_string(),
        window,
        canvas: [window[0] + 2 * grow, window[1] + 2 * grow],
        passes,
        copy_us,
    })
}

/// The copy of one backdrop frame into the canvas texture (what `record_pending` records): wall time of 200 copies
/// queued together and waited for, which is the GPU's own time when the queue stays full.
fn copy_cost(rig: &Rig) -> f64 {
    let gpu = &rig.gpu;
    let [w, h] = [
        rig.window[0] + 2 * rig.grow.unwrap_or(0),
        rig.window[1] + 2 * rig.grow.unwrap_or(0),
    ];
    let from = gpu.backdrop_texture("bench from", w, h, BACKDROP_FORMAT);
    let to = gpu.backdrop_texture("bench to", w, h, BACKDROP_FORMAT);
    let extent = wgpu::Extent3d {
        width: w,
        height: h,
        depth_or_array_layers: 1,
    };
    let run = |n: u32| {
        let started = std::time::Instant::now();
        for _ in 0..n {
            let mut enc = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            enc.copy_texture_to_texture(from.as_image_copy(), to.as_image_copy(), extent);
            gpu.queue.submit([enc.finish()]);
        }
        gpu.wait();
        started.elapsed().as_secs_f64() * 1e6 / f64::from(n)
    };
    run(20);
    run(200)
}

fn print(c: &Cost) {
    let total: f64 = c.passes.iter().map(|p| p.2).sum();
    println!(
        "\n### {}: window {}x{}, canvas {}x{} ({:.2} Mpx), {} passes, passes {total:.0} us + copy {:.0} us = {:.0} us/frame",
        c.name,
        c.window[0],
        c.window[1],
        c.canvas[0],
        c.canvas[1],
        f64::from(c.canvas[0] * c.canvas[1]) / 1e6,
        c.passes.len(),
        c.copy_us,
        total + c.copy_us
    );
    for (label, size, us) in &c.passes {
        println!("    {label:<12} {size:<28} {us:7.1} us");
    }
}

/// The owner's scenes (settings.json, scale 0.75/0.78, 2560x1440 at 100 %).
fn scenes() -> Vec<(&'static str, [u32; 2], Vec<P>)> {
    let flat = |w: f32, h: f32| P {
        rect: at(0.0, 0.0, w, h),
        radius: 0.0,
        flat: true,
        bounds: None,
    };
    let dock = |w: f32, h: f32, bounds: Option<RectF>| P {
        rect: at((800.0 - w) / 2.0, 0.0, w, h),
        radius: 20.0,
        flat: false,
        bounds,
    };
    let widest = Some(at(100.0, 0.0, 600.0, 160.0));
    vec![
        (
            "top bar 2560x29 (strip)",
            [2560, 29],
            vec![flat(2560.0, 29.0)],
        ),
        (
            "dock at rest 476x121",
            [800, 160],
            vec![dock(476.0, 121.0, widest)],
        ),
        (
            "dock magnified 600x160",
            [800, 160],
            vec![dock(600.0, 160.0, widest)],
        ),
        (
            "dock rest + label pill 120x36",
            [800, 200],
            vec![
                dock(476.0, 121.0, widest),
                P {
                    rect: at(340.0, 130.0, 120.0, 36.0),
                    radius: 18.0,
                    flat: false,
                    bounds: None,
                },
            ],
        ),
        (
            "popover 604x249",
            [640, 285],
            vec![P {
                rect: at(18.0, 12.0, 604.0, 249.0),
                radius: 16.0,
                flat: false,
                bounds: None,
            }],
        ),
    ]
}

#[test]
#[ignore = "a measurement: run it on purpose, with --nocapture"]
fn gpu_cost_of_the_shells_scenes() {
    let mut any = false;
    for (name, window, pieces) in scenes() {
        let Some(cost) = measure(name, window, &pieces, 32, 200) else {
            eprintln!("no DX12 adapter: skipped");
            return;
        };
        any = true;
        print(&cost);
        assert!(cost.passes.iter().all(|p| p.2.is_finite()));
    }
    assert!(any);
}
