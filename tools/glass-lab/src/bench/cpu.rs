//! CPU cost of one animated frame of the scene: the setters, `prepare` and `encode_layer`,
//! timed with the wall clock (median and p95 over many frames). Nothing here needs timestamp
//! queries; the GPU never runs the encoded passes (the command buffer is dropped, an empty
//! submit flushes the buffer writes), so the numbers are what the CPU spends per frame in the
//! scene and the driver layer, at the rates of dock magnification and tray motion (240-280 Hz).

use std::time::Instant;

use dbb_glass::{
    scene::ImageId, Alpha, Fill, GlassItem, GlassParams, Gpu, ItemId, ItemKind, LayerPipelines,
    Quad, RectF, Scene, SceneOutput,
};

const WARMUP: usize = 300;
const FRAMES: usize = 3000;

/// How the quads of a rig move.
#[derive(Clone, Copy)]
enum Motion {
    /// Dock magnification: a bump that follows the pointer along the row; the quads near it
    /// grow and shift.
    Wave,
    /// Tray motion: every chip slides sideways and fades a little.
    Slide,
}

struct Mover {
    id: ItemId,
    home: RectF,
}

struct Rig {
    name: &'static str,
    scene: Scene,
    movers: Vec<Mover>,
    motion: Motion,
    image: ImageId,
    layer: wgpu::Texture,
}

/// The numbers of one frame.
struct Frame {
    set_prepare: f64,
    encode: f64,
    replanned: bool,
    writes: u32,
}

fn glass_item(centre: [i32; 2], size: [f32; 2], base: &GlassParams) -> GlassItem {
    GlassItem {
        centre,
        params: GlassParams {
            size_px: size,
            corner_radius_px: size[1] / 2.0,
            ..base.clone()
        }
        // Blur pinned, like an animated glass of the shell must.
        .with_blur(8.0, 2),
    }
}

fn quad(rect: RectF, image: ImageId) -> Quad {
    Quad {
        rect,
        corner_radius_px: rect.w / 4.0,
        fill: Fill::Solid([1.0; 4]),
        image: Some(image),
        opacity: 1.0,
    }
}

/// A glass item of a spec: stacking value, centre and size.
type GlassSpec = (i32, [i32; 2], [f32; 2]);

/// One scene of the table: glass items, then `count` moving quads in a row at z 10 and
/// `statics` more quads that never move.
struct Spec {
    name: &'static str,
    glass: &'static [GlassSpec],
    count: usize,
    side: f32,
    statics: usize,
    motion: Motion,
}

const PANEL: GlassSpec = (0, [960, 960], [760.0, 96.0]);
const PILL: GlassSpec = (0, [960, 960], [300.0, 40.0]);
const PLATE: GlassSpec = (5, [900, 960], [60.0, 32.0]);

const SPECS: [Spec; 3] = [
    Spec {
        name: "dock: panel + 12 icons",
        glass: &[PANEL],
        count: 12,
        side: 56.0,
        statics: 0,
        motion: Motion::Wave,
    },
    Spec {
        name: "tray: pill + plate + 8 chips",
        glass: &[PILL, PLATE],
        count: 8,
        side: 24.0,
        statics: 0,
        motion: Motion::Slide,
    },
    Spec {
        name: "dock + 200 static quads",
        glass: &[PANEL],
        count: 12,
        side: 56.0,
        statics: 200,
        motion: Motion::Wave,
    },
];

/// A layer scene of `spec` over `backdrop`, prepared once.
fn build(
    gpu: &Gpu,
    pipelines: &LayerPipelines,
    backdrop: &wgpu::Texture,
    base: &GlassParams,
    spec: &Spec,
) -> Result<Rig, String> {
    let Spec {
        name,
        glass,
        count,
        side,
        statics,
        motion,
    } = *spec;
    let window = [1400u32, 280u32];
    let layer = gpu.target("cpu bench layer", window[0], window[1]);
    let mut scene = Scene::new(
        gpu,
        pipelines,
        backdrop,
        SceneOutput::Layer {
            origin: [260, 800],
            size: window,
            clear: wgpu::Color::TRANSPARENT,
        },
    );
    for &(z, centre, size) in glass {
        scene.insert(z, ItemKind::Glass(glass_item(centre, size, base)));
    }
    let px = 64u32;
    let rgba = vec![200u8; (px * px * 4) as usize];
    let image = scene
        .add_image(gpu, &rgba, px, px, Alpha::Straight)
        .map_err(|e| e.to_string())?;
    let (cx, cy) = (960.0f32, glass.first().map_or(960.0, |g| g.1[1] as f32));
    let pitch = side * 1.15;
    let mut movers = Vec::new();
    for k in 0..count {
        let home = RectF {
            x: cx - count as f32 * pitch / 2.0 + k as f32 * pitch,
            y: cy - side / 2.0,
            w: side,
            h: side,
        };
        let id = scene.insert(10, ItemKind::Quad(quad(home, image)));
        movers.push(Mover { id, home });
    }
    for k in 0..statics {
        let rect = RectF {
            x: 300.0 + (k % 100) as f32 * 12.0,
            y: 820.0 + (k / 100) as f32 * 12.0,
            w: 10.0,
            h: 10.0,
        };
        scene.insert(10, ItemKind::Quad(quad(rect, image)));
    }
    scene.prepare(gpu).map_err(|e| format!("{name}: {e}"))?;
    Ok(Rig {
        name,
        scene,
        movers,
        motion,
        image,
        layer,
    })
}

impl Rig {
    /// Moves the quads for frame `frame` (the setters are part of the measured cost).
    fn animate(&mut self, frame: usize) {
        let Self {
            scene,
            movers,
            motion,
            image,
            ..
        } = self;
        // Same look as `build`, new rect: what a caller of `set_quad` does every frame.
        let mut set = |id: ItemId, rect: RectF, opacity: f32| {
            scene.set_quad(
                id,
                &Quad {
                    opacity,
                    ..quad(rect, *image)
                },
            );
        };
        let phase = (frame % 480) as f32 / 480.0;
        match motion {
            Motion::Wave => {
                let sweep = (phase * std::f32::consts::TAU).sin() * 0.5 + 0.5;
                let first = movers.first().map_or(0.0, |m| m.home.x);
                let last = movers.last().map_or(0.0, |m| m.home.x);
                let pointer = first + (last - first) * sweep;
                for m in movers.iter() {
                    let bump = (1.0 - (m.home.x - pointer).abs() / 330.0).max(0.0);
                    let scale = 1.0 + 0.7 * bump;
                    let rect = RectF {
                        x: m.home.x - (scale - 1.0) * m.home.w / 2.0 + bump * 6.0,
                        y: m.home.y - (scale - 1.0) * m.home.h,
                        w: m.home.w * scale,
                        h: m.home.h * scale,
                    };
                    set(m.id, rect, 1.0);
                }
            }
            Motion::Slide => {
                let dx = (phase * std::f32::consts::TAU).sin() * 14.0;
                for (k, m) in movers.iter().enumerate() {
                    let rect = RectF {
                        x: m.home.x + dx,
                        ..m.home
                    };
                    set(m.id, rect, 0.7 + 0.3 * ((k % 3) as f32 / 2.0));
                }
            }
        }
    }
    /// One animated frame, timed.
    fn frame(&mut self, gpu: &Gpu, frame: usize) -> Frame {
        let start = Instant::now();
        self.animate(frame);
        let drawn = self.scene.prepare(gpu).expect("prepare");
        let prepared = Instant::now();
        let stats = self.scene.stats();
        if drawn {
            let view = self
                .layer
                .create_view(&wgpu::TextureViewDescriptor::default());
            let mut encoder = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            self.scene.encode_layer(&mut encoder, &view, None);
            drop(encoder.finish());
        }
        let encoded = Instant::now();
        // Flushes the buffer writes; the dropped command buffer never reaches the GPU.
        gpu.queue.submit([]);
        Frame {
            set_prepare: micros(prepared - start),
            encode: micros(encoded - prepared),
            replanned: stats.replanned,
            writes: stats.buffers_written,
        }
    }
}

fn micros(d: std::time::Duration) -> f64 {
    d.as_secs_f64() * 1e6
}

/// Median and 95th percentile of `values` (usus).
fn median_p95(values: &mut [f64]) -> (f64, f64) {
    values.sort_by(f64::total_cmp);
    let at = |p: f64| values[((values.len() - 1) as f64 * p).round() as usize];
    (at(0.5), at(0.95))
}

fn measure(gpu: &Gpu, rig: &mut Rig) {
    for frame in 0..WARMUP {
        rig.frame(gpu, frame);
    }
    gpu.wait();
    let mut set_prepare = Vec::with_capacity(FRAMES);
    let mut encode = Vec::with_capacity(FRAMES);
    let mut total = Vec::with_capacity(FRAMES);
    let (mut replans, mut writes) = (0usize, 0u64);
    for frame in WARMUP..WARMUP + FRAMES {
        let f = rig.frame(gpu, frame);
        set_prepare.push(f.set_prepare);
        encode.push(f.encode);
        total.push(f.set_prepare + f.encode);
        replans += usize::from(f.replanned);
        writes += u64::from(f.writes);
        if frame % 64 == 63 {
            let _ = gpu.device.poll(wgpu::PollType::Poll);
        }
    }
    let (sp, sp95) = median_p95(&mut set_prepare);
    let (en, en95) = median_p95(&mut encode);
    let (tot, tot95) = median_p95(&mut total);
    println!(
        "| {} | {} | {:.1} / {:.1} | {:.1} / {:.1} | {:.1} / {:.1} | {:.0}% | {:.1} |",
        rig.name,
        rig.movers.len(),
        sp,
        sp95,
        en,
        en95,
        tot,
        tot95,
        replans as f64 * 100.0 / FRAMES as f64,
        writes as f64 / FRAMES as f64,
    );
}

/// The CPU rows: a dock row, a tray row and a scene with many quads.
pub fn run(gpu: &Gpu, backdrop: &wgpu::Texture, base: &GlassParams) {
    let pipelines = LayerPipelines::new(&gpu.device, &gpu.queue);
    println!(
        "\n## CPU per animated frame, us: setters + prepare, encode, total; median / p95 over {FRAMES} frames after {WARMUP} warm-up\n"
    );
    println!("| scene | moving quads | set + prepare | encode | total | frames re-planned | buffer writes / frame |");
    println!("|---|---|---|---|---|---|---|");
    for spec in &SPECS {
        match build(gpu, &pipelines, backdrop, base, spec) {
            Ok(mut rig) => measure(gpu, &mut rig),
            Err(e) => println!("| {} | error: {e} |", spec.name),
        }
    }
}
