//! Headless Liquid Glass spike. `cargo run` renders reference / final / transparent /
//! compare PNGs for a procedural backdrop and a Windows wallpaper into `out/`.
//!
//! Options (all optional):
//!   --out DIR            output directory (default: out)
//!   --backend vulkan|dx12  force a wgpu backend (default: wgpu chooses)
//!   --image PATH         wallpaper image (default: Windows stock wallpaper if present)
//!   --no-wallpaper       render the procedural pattern only
//!   --set name=value     override a final-look parameter, repeatable (see params.rs)
//!   --bench              also run the GPU timing table (needs TIMESTAMP_QUERY)
//!   --no-render          skip the PNGs (useful with --bench)
//!   --quiet-diagnose     skip the CPU shading-maths tables

mod backdrop;
mod bench;
mod diagnose;
mod imageio;
mod render;

// The shader code lives in the library (shared with the glass-preview tool); the helper
// modules above refer to it as `crate::blur` etc.
use glass_shader::{blur, glass, gpu, params, reference};

use std::{path::PathBuf, process::ExitCode};

use gpu::{Gpu, Rect};
use imageio::Image;
use params::{GlassParams, RefParams};

struct Args {
    out: PathBuf,
    backends: wgpu::Backends,
    image: Option<String>,
    no_wallpaper: bool,
    sets: Vec<(String, String)>,
    bench: bool,
    no_render: bool,
    quiet_diagnose: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        out: PathBuf::from("out"),
        backends: wgpu::Backends::PRIMARY,
        image: None,
        no_wallpaper: false,
        sets: Vec::new(),
        bench: false,
        no_render: false,
        quiet_diagnose: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--out" => args.out = PathBuf::from(value("--out")?),
            "--backend" => {
                args.backends = match value("--backend")?.as_str() {
                    "vulkan" => wgpu::Backends::VULKAN,
                    "dx12" => wgpu::Backends::DX12,
                    other => return Err(format!("unknown backend {other}")),
                }
            }
            "--image" => args.image = Some(value("--image")?),
            "--no-wallpaper" => args.no_wallpaper = true,
            "--set" => {
                let v = value("--set")?;
                let (k, val) = v.split_once('=').ok_or("--set wants name=value")?;
                args.sets.push((k.to_string(), val.to_string()));
            }
            "--bench" => args.bench = true,
            "--no-render" => args.no_render = true,
            "--quiet-diagnose" => args.quiet_diagnose = true,
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(args)
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let args = parse_args()?;
    let mut params = GlassParams::default();
    for (k, v) in &args.sets {
        params.set(k, v)?;
    }

    let gpu = Gpu::new(args.backends)?;
    println!(
        "adapter: {} | backend: {:?} | type: {:?} | driver: {} {} | timestamps: {}",
        gpu.info.name,
        gpu.info.backend,
        gpu.info.device_type,
        gpu.info.driver,
        gpu.info.driver_info,
        gpu.timestamps
    );

    if !args.quiet_diagnose {
        diagnose::run(&params);
    }

    let mut backdrops = vec![backdrop::pattern([
        (backdrop::PATTERN_W / 2) as i32,
        (backdrop::PATTERN_H / 2) as i32,
    ])];
    if !args.no_wallpaper {
        let path = args
            .image
            .clone()
            .unwrap_or_else(|| backdrop::DEFAULT_WALLPAPER.to_string());
        match backdrop::from_file(&path) {
            Ok(b) => backdrops.push(b),
            Err(e) if args.image.is_none() => println!("no wallpaper backdrop ({e})"),
            Err(e) => return Err(e),
        }
    }

    backdrops.push(backdrop::flat());

    for bd in &backdrops {
        let centre = [(bd.w / 2) as i32, (bd.h / 2) as i32];
        let texture = gpu.upload_rgba8(bd.name, &bd.rgba, bd.w, bd.h);
        if !args.no_render {
            render_set(&gpu, bd, &texture, centre, &params, &args)?;
        }
        if args.bench && bd.name == "pattern" {
            bench::run(&gpu, &texture, centre, &params);
        }
    }

    gpu.wait();
    match gpu.error_count() {
        0 => {
            println!("\nwgpu validation errors: 0");
            Ok(())
        }
        n => Err(format!("{n} wgpu validation/device error(s)")),
    }
}

fn render_set(
    gpu: &Gpu,
    bd: &backdrop::Backdrop,
    texture: &wgpu::Texture,
    centre: [i32; 2],
    params: &GlassParams,
    args: &Args,
) -> Result<(), String> {
    let dir = args.out.join(bd.name);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    println!("\n# backdrop: {} ({}x{})", bd.name, bd.w, bd.h);

    let (reference, glass_rect) = render::reference(gpu, texture, centre, &RefParams::default());
    let (composite, rect) = render::composite(gpu, texture, centre, params, None);
    let (layer, layer_rect) = render::layer(gpu, texture, centre, params);
    assert_eq!(rect, layer_rect);

    imageio::save_png(&dir.join("reference.png"), &reference, bd.w, bd.h)?;
    imageio::save_png(&dir.join("final.png"), &composite, bd.w, bd.h)?;
    imageio::save_png(
        &dir.join("final-transparent.png"),
        &imageio::unpremultiply(&layer),
        rect.w,
        rect.h,
    )?;
    let sheet = imageio::compare_sheet(
        &Image {
            rgba: reference.clone(),
            w: bd.w,
            h: bd.h,
        },
        &Image {
            rgba: composite.clone(),
            w: bd.w,
            h: bd.h,
        },
        glass_rect,
    );
    imageio::save_png(&dir.join("compare.png"), &sheet.rgba, sheet.w, sheet.h)?;

    // Layer sanity: transparent outside the glass, valid premultiplied colour, and the
    // layer blended over the backdrop equals the GPU-composited image.
    let stats = render::layer_stats(&layer);
    println!(
        "layer {}x{}: transparent {} | partial {} | opaque {} | rgb>alpha {} | dirty transparent {}",
        rect.w, rect.h, stats.transparent, stats.partial, stats.opaque,
        stats.invalid_premultiplied, stats.dirty_transparent
    );
    let cpu = render::over_on_cpu(&layer, &bd.rgba, bd.w, rect);
    let d = render::diff_in_rect(&cpu, &composite, bd.w, rect);
    println!(
        "layer over backdrop (CPU) vs composited (GPU blend): mean {:.3}, max {} levels",
        d.mean_abs, d.max_abs
    );
    let outside_changed = changed_outside(&composite, &bd.rgba, bd.w, bd.h, rect);
    println!("pixels changed outside the draw rect: {outside_changed}");

    if bd.name == "lighting-flat" {
        print_edge_profiles(&reference, &composite, &bd.rgba, bd.w, glass_rect);
    }

    let (mean, max) = render::blur_selftest(
        gpu,
        texture,
        &bd.rgba,
        centre,
        &GlassParams {
            blur_half_res: false,
            ..params.clone()
        },
    );
    println!(
        "GPU linear-tap blur vs exact CPU Gaussian (sigma {}): mean {:.3}, max {:.2} levels",
        params.blur_sigma_px, mean, max
    );
    println!(
        "wrote {}",
        std::fs::canonicalize(&dir).unwrap_or(dir).display()
    );
    Ok(())
}

/// On the flat backdrop everything above the base colour is lighting. Prints the added
/// brightness (green channel levels) going inward from the edge, per side and corner arc.
/// k = -1 is the pixel just outside the glass, k = 0 the first row/column inside.
fn print_edge_profiles(reference: &[u8], fin: &[u8], backdrop: &[u8], w: u32, glass: Rect) {
    let base = i32::from(backdrop[1]);
    let at = |img: &[u8], x: i32, y: i32| {
        i32::from(img[((y as u32 * w + x as u32) * 4 + 1) as usize]) - base
    };
    let (cx, cy) = (glass.x + glass.w as i32 / 2, glass.y + glass.h as i32 / 2);
    let (x1, y1) = (glass.x + glass.w as i32 - 1, glass.y + glass.h as i32 - 1);
    let radius = 60.0f32;
    let c = std::f32::consts::FRAC_1_SQRT_2;
    // Corner arc centres: glass corner + radius inward.
    let tl = (glass.x as f32 + radius, glass.y as f32 + radius);
    let br = (x1 as f32 + 1.0 - radius, y1 as f32 + 1.0 - radius);
    type Walk = Box<dyn Fn(i32) -> (i32, i32)>;
    let sides: Vec<(&str, Walk)> = vec![
        ("top", Box::new(move |k| (cx, glass.y + k))),
        ("left", Box::new(move |k| (glass.x + k, cy))),
        ("bottom", Box::new(move |k| (cx, y1 - k))),
        ("right", Box::new(move |k| (x1 - k, cy))),
        (
            "top-left arc",
            Box::new(move |k| {
                let r = radius - k as f32 - 0.5;
                ((tl.0 - r * c) as i32, (tl.1 - r * c) as i32)
            }),
        ),
        (
            "bottom-right arc",
            Box::new(move |k| {
                let r = radius - k as f32 - 0.5;
                ((br.0 + r * c) as i32, (br.1 + r * c) as i32)
            }),
        ),
    ];
    println!(
        "added brightness over the flat backdrop (green levels), k = -1 .. 7 px from the edge"
    );
    println!(
        "| side | look | {} |",
        (-1..8)
            .map(|k| format!("k={k}"))
            .collect::<Vec<_>>()
            .join(" | ")
    );
    println!("|---|---|{}", "---|".repeat(9));
    for (name, walk) in &sides {
        for (look, img) in [("reference", reference), ("final", fin)] {
            let vals: Vec<i32> = (-1..8)
                .map(|k| {
                    let (x, y) = walk(k);
                    at(img, x, y)
                })
                .collect();
            println!(
                "| {name} | {look} | {} |",
                vals.iter()
                    .map(i32::to_string)
                    .collect::<Vec<_>>()
                    .join(" | ")
            );
        }
    }
}

fn changed_outside(out: &[u8], backdrop: &[u8], w: u32, h: u32, rect: Rect) -> usize {
    let mut n = 0;
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let inside = x >= rect.x
                && x < rect.x + rect.w as i32
                && y >= rect.y
                && y < rect.y + rect.h as i32;
            if !inside {
                let i = ((y as u32 * w + x as u32) * 4) as usize;
                if out[i..i + 4] != backdrop[i..i + 4] {
                    n += 1;
                }
            }
        }
    }
    n
}
