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
//!   --appearance-sweep   instead of the default run, check C only: pattern, wallpaper and night at
//!                        appearance 0 / 0.5 / 1 into out/<backdrop>/appearance-*.png
//!
//!   --layers             instead of the default run, render the z-ordered layer demo scenes
//!                        (Composite and Layer) into out/layers/*.png and check them; with
//!                        --bench also print the layer rows L1-L5 after the timing table
//!
//! A plain run also renders the flat-dark, flat-light, night and daylight backdrops and
//! prints checks A (edge profile), B (adaptivity) and D (layer and blur self-tests).

mod backdrop;
mod bench;
mod diagnose;
mod edge_check;
mod imageio;
mod layers_demo;
mod look_check;
mod render;

// The shader code lives in the library (shared with the glass-preview tool); the helper
// modules above refer to it as `crate::blur` etc.
use glass_shader::{blur, glass, gpu, layers, params, plan, reference};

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
    appearance_sweep: bool,
    layers: bool,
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
        appearance_sweep: false,
        layers: false,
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
            "--appearance-sweep" => args.appearance_sweep = true,
            "--layers" => args.layers = true,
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

    if !args.quiet_diagnose && !args.appearance_sweep && !args.layers {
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

    let upload = |bd: &backdrop::Backdrop| gpu.upload_rgba8(bd.name, &bd.rgba, bd.w, bd.h);
    let mut failed_checks = 0;
    if args.layers {
        // The layer scenes only: pattern and wallpaper, no other checks.
        let textures: Vec<_> = backdrops.iter().map(upload).collect();
        for (bd, texture) in backdrops.iter().zip(&textures) {
            if !args.no_render {
                failed_checks += layers_demo::run(&gpu, bd, texture, &params, &args.out)?;
            }
            if args.bench && bd.name == "pattern" {
                let centre = layers_demo::centre_of([bd.w, bd.h]);
                bench::run(&gpu, texture, centre, &params);
                failed_checks += bench::run_layers(&gpu, texture, &params)?;
            }
        }
    } else if args.appearance_sweep {
        // Check C only: the sweep has its own backdrop set and writes its own files.
        backdrops.push(backdrop::night());
        let textures: Vec<_> = backdrops.iter().map(upload).collect();
        let items: Vec<_> = backdrops.iter().zip(&textures).collect();
        failed_checks += look_check::appearance_sweep(&gpu, &items, &params, &args.out)?;
    } else {
        backdrops.push(backdrop::flat());
        // The first `full` backdrops get every check; the adaptivity backdrops (check B) only
        // their PNGs and the layer checks, to keep the run short.
        let full = backdrops.len();
        if !args.no_render {
            backdrops.extend([
                backdrop::flat_dark(),
                backdrop::flat_light(),
                backdrop::night(),
                backdrop::daylight(),
            ]);
        }
        let textures: Vec<_> = backdrops.iter().map(upload).collect();
        for (i, (bd, texture)) in backdrops.iter().zip(&textures).enumerate() {
            let centre = [(bd.w / 2) as i32, (bd.h / 2) as i32];
            if !args.no_render {
                failed_checks += render_set(&gpu, bd, texture, centre, &params, &args, i < full)?;
            }
            if args.bench && bd.name == "pattern" {
                bench::run(&gpu, texture, centre, &params);
            }
        }
        if !args.no_render {
            let items: Vec<_> = backdrops.iter().zip(&textures).collect();
            failed_checks += look_check::adaptivity(&gpu, &items);
        }
    }

    gpu.wait();
    println!("\nwgpu validation errors: {}", gpu.error_count());
    if gpu.error_count() > 0 {
        return Err(format!(
            "{} wgpu validation/device error(s)",
            gpu.error_count()
        ));
    }
    match failed_checks {
        0 => Ok(()),
        n => Err(format!("{n} check row(s) FAILED")),
    }
}

fn render_set(
    gpu: &Gpu,
    bd: &backdrop::Backdrop,
    texture: &wgpu::Texture,
    centre: [i32; 2],
    params: &GlassParams,
    args: &Args,
    full_checks: bool,
) -> Result<usize, String> {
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

    let mut failed_checks = 0;
    if bd.name == "lighting-flat" {
        print_edge_profiles(&reference, &composite, &bd.rgba, bd.w, glass_rect, params);
        failed_checks += edge_check::run(gpu, texture, &bd.rgba, bd.w, centre);
    }

    if full_checks {
        failed_checks += blur_checks(gpu, texture, &bd.rgba, centre, params);
    }
    println!(
        "wrote {}",
        std::fs::canonicalize(&dir).unwrap_or(dir).display()
    );
    Ok(failed_checks)
}

/// One blur self-test row: sigma in full-resolution px, decimation, and the PASS band
/// against the exact CPU Gaussian (mean and max error in 8-bit levels, minimum PSNR in dB).
struct BlurCheck {
    sigma: f32,
    decimation: u32,
    max_mean: f64,
    max_max: f64,
    min_psnr: f64,
}

/// Blur self-test rows. Decimation 1 must match the exact Gaussian to 1.1 levels max (the
/// rounding of the 8-bit target and the bilinear weights).
///
/// Above 1 the chain is an approximation by design: a downsample pass box-averages `d x d`
/// blocks into an 8-bit texture (a variance of `(d^2 - 1) / 12` px the exact Gaussian does
/// not have, and one more rounding) and the glass shader samples the decimated output
/// bilinearly. The error is largest at the bottom of each automatic range (sigma 4 at 2x, 12
/// at 4x, 36 at 8x: the per-pass sigma is only 2, 3 and 4.5 decimated px) and on the
/// synthetic `pattern` backdrop, which is all fine detail. Before every source row and
/// column reached the output (one bilinear tap per decimated pixel dropped 2 of 4 at 4x) the
/// worst case was mean 2.9 / max 27 / 35.3 dB (`pattern`, sigma 12 at 4x) and the band was
/// mean 3.5, max 35, PSNR 33. Measured now, `pattern` / wallpaper, mean / max / PSNR: sigma
/// 4 at 2x 0.81 / 7.4 / 47.7 dB and 0.26 / 7.0 / 57.1 dB, 6 at 2x 0.33 / 2.4 / 56.0 dB,
/// 12 at 4x 0.40 / 2.8 / 54.0 dB, 40 at 4x 0.22 / 2.0 / 59.2 dB, 36 at 8x 0.32 / 4.9 /
/// 55.3 dB, 40 at 8x 0.30 / 4.5 / 56.0 dB, 80 at 8x 0.24 / 2.1 / 58.6 dB (the README has
/// them all). The band is the worst of those plus about 20 %: mean 1.0 level, max 9, PSNR
/// 45 dB.
const BLUR_CHECKS: [BlurCheck; 9] = [
    BlurCheck {
        sigma: 6.0,
        decimation: 1,
        max_mean: 0.5,
        max_max: 1.1,
        min_psnr: 50.0,
    },
    BlurCheck {
        sigma: 3.9,
        decimation: 1,
        max_mean: 0.5,
        max_max: 1.1,
        min_psnr: 50.0,
    },
    BlurCheck {
        sigma: 4.0,
        decimation: 2,
        max_mean: 1.0,
        max_max: 9.0,
        min_psnr: 45.0,
    },
    BlurCheck {
        sigma: 6.0,
        decimation: 2,
        max_mean: 1.0,
        max_max: 9.0,
        min_psnr: 45.0,
    },
    BlurCheck {
        sigma: 12.0,
        decimation: 4,
        max_mean: 1.0,
        max_max: 9.0,
        min_psnr: 45.0,
    },
    BlurCheck {
        sigma: 40.0,
        decimation: 4,
        max_mean: 1.0,
        max_max: 9.0,
        min_psnr: 45.0,
    },
    BlurCheck {
        sigma: 36.0,
        decimation: 8,
        max_mean: 1.0,
        max_max: 9.0,
        min_psnr: 45.0,
    },
    BlurCheck {
        sigma: 40.0,
        decimation: 8,
        max_mean: 1.0,
        max_max: 9.0,
        min_psnr: 45.0,
    },
    BlurCheck {
        sigma: 80.0,
        decimation: 8,
        max_mean: 1.0,
        max_max: 9.0,
        min_psnr: 45.0,
    },
];

/// Runs `BLUR_CHECKS` on one backdrop and prints a PASS / FAIL line per row. Returns the
/// number of failed rows.
fn blur_checks(
    gpu: &Gpu,
    texture: &wgpu::Texture,
    rgba: &[u8],
    centre: [i32; 2],
    params: &GlassParams,
) -> usize {
    let mut failed = 0;
    for check in &BLUR_CHECKS {
        let pinned = params.clone().with_blur(check.sigma, check.decimation);
        let e = render::blur_selftest(gpu, texture, rgba, centre, &pinned);
        let ok = e.mean <= check.max_mean && e.max <= check.max_max && e.psnr >= check.min_psnr;
        failed += usize::from(!ok);
        println!(
            "blur vs exact CPU Gaussian, sigma {} decimation {}: mean {:.3}, max {:.2} levels, PSNR {:.1} dB (band: mean <= {}, max <= {}, PSNR >= {}) {}",
            check.sigma,
            check.decimation,
            e.mean,
            e.max,
            e.psnr,
            check.max_mean,
            check.max_max,
            check.min_psnr,
            if ok { "PASS" } else { "FAIL" }
        );
    }
    failed
}

/// On the flat backdrop everything above the base colour is lighting. Prints the added
/// brightness (green channel levels) going inward from the edge, per side and corner arc.
/// k = -1 is the pixel just outside the glass, k = 0 the first row/column inside.
fn print_edge_profiles(
    reference: &[u8],
    fin: &[u8],
    backdrop: &[u8],
    w: u32,
    glass: Rect,
    params: &GlassParams,
) {
    let base = i32::from(backdrop[1]);
    let at = |img: &[u8], x: i32, y: i32| {
        i32::from(img[((y as u32 * w + x as u32) * 4 + 1) as usize]) - base
    };
    let (cx, cy) = (glass.x + glass.w as i32 / 2, glass.y + glass.h as i32 / 2);
    let (x1, y1) = (glass.x + glass.w as i32 - 1, glass.y + glass.h as i32 - 1);
    let radius = params.corner_radius_px;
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
