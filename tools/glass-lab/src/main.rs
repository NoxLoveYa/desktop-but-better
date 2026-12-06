//! Headless Liquid Glass spike. `cargo run` renders reference / final / transparent /
//! compare PNGs for a procedural backdrop and a Windows wallpaper into `out/`.
//!
//! Options (all optional):
//!   --out DIR            output directory (default: out/ next to Cargo.toml, tools/glass-lab/out)
//!   --backend vulkan|dx12  wgpu backend (default: dx12)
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
//!   --overlay            instead of the default run, render the overlay-only glass (option B of
//!                        the look doc) against the shader's Layer output into out/overlay/*.png
//!                        and check the doc's overlay acceptance
//!
//! A plain run also renders the flat-dark, flat-light, night and daylight backdrops and
//! prints checks A (edge profile), B (adaptivity) and D (layer and blur self-tests).

mod backdrop;
mod bench;
mod checks;
mod cli;
mod default_run;
mod imageio;
mod layers_demo;
mod overlay;
mod render;

use std::process::ExitCode;

use checks::{diagnose, look};
use dbb_glass::{GlassParams, Gpu};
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
    let args = cli::parse_args()?;
    let mut params = GlassParams::default();
    for (k, v) in &args.sets {
        params.set(k, v).map_err(|e| e.to_string())?;
    }

    let gpu = Gpu::new(args.backends).map_err(|e| e.to_string())?;
    println!(
        "adapter: {} | backend: {:?} | type: {:?} | driver: {} {} | timestamps: {}",
        gpu.info.name,
        gpu.info.backend,
        gpu.info.device_type,
        gpu.info.driver,
        gpu.info.driver_info,
        gpu.timestamps
    );

    if args.overlay {
        // The overlay acceptance only: it makes its own flat backdrops.
        return finish(&gpu, overlay::run(&gpu, &params, &args.out)?);
    }

    if !args.quiet_diagnose && !args.appearance_sweep && !args.layers {
        diagnose::run(&params);
    }

    let backdrops = load_backdrops(&args)?;
    let failed_checks = if args.layers {
        run_layers_demo(&gpu, &args, &params, &backdrops)?
    } else if args.appearance_sweep {
        run_appearance_sweep(&gpu, &args, &params, backdrops)?
    } else {
        run_default(&gpu, &args, &params, backdrops)?
    };

    finish(&gpu, failed_checks)
}

/// The pattern backdrop, and the wallpaper unless `--no-wallpaper`.
fn load_backdrops(args: &cli::Args) -> Result<Vec<backdrop::Backdrop>, String> {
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
    Ok(backdrops)
}

/// The layer demo scenes, with the timing rows under `--bench`. Returns the failed checks.
fn run_layers_demo(
    gpu: &Gpu,
    args: &cli::Args,
    params: &GlassParams,
    backdrops: &[backdrop::Backdrop],
) -> Result<usize, String> {
    let upload = |bd: &backdrop::Backdrop| gpu.upload_rgba8(bd.name, &bd.rgba, bd.w, bd.h);
    let mut failed_checks = 0;
    // The layer scenes only: pattern and wallpaper, no other checks.
    let textures: Vec<_> = backdrops.iter().map(upload).collect();
    for (bd, texture) in backdrops.iter().zip(&textures) {
        if !args.no_render {
            failed_checks += layers_demo::run(gpu, bd, texture, params, &args.out)?;
        }
        if args.bench && bd.name == "pattern" {
            let centre = layers_demo::centre_of([bd.w, bd.h]);
            bench::run(gpu, texture, centre, params);
            failed_checks += bench::run_layers(gpu, texture, params)?;
        }
    }
    Ok(failed_checks)
}

/// Check C only. Returns the failed rows.
fn run_appearance_sweep(
    gpu: &Gpu,
    args: &cli::Args,
    params: &GlassParams,
    mut backdrops: Vec<backdrop::Backdrop>,
) -> Result<usize, String> {
    let upload = |bd: &backdrop::Backdrop| gpu.upload_rgba8(bd.name, &bd.rgba, bd.w, bd.h);
    let mut failed_checks = 0;
    // Check C only: the sweep has its own backdrop set and writes its own files.
    backdrops.push(backdrop::night());
    let textures: Vec<_> = backdrops.iter().map(upload).collect();
    let items: Vec<_> = backdrops.iter().zip(&textures).collect();
    failed_checks += look::appearance_sweep(gpu, &items, params, &args.out)?;
    Ok(failed_checks)
}

/// The plain run: every check on the first backdrops, the PNGs of the adaptivity backdrops.
fn run_default(
    gpu: &Gpu,
    args: &cli::Args,
    params: &GlassParams,
    mut backdrops: Vec<backdrop::Backdrop>,
) -> Result<usize, String> {
    let upload = |bd: &backdrop::Backdrop| gpu.upload_rgba8(bd.name, &bd.rgba, bd.w, bd.h);
    let mut failed_checks = 0;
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
            failed_checks +=
                default_run::render_set(gpu, bd, texture, centre, params, args, i < full)?;
        }
        if args.bench && bd.name == "pattern" {
            bench::run(gpu, texture, centre, params);
        }
    }
    if !args.no_render {
        let items: Vec<_> = backdrops.iter().zip(&textures).collect();
        failed_checks += look::adaptivity(gpu, &items);
    }
    Ok(failed_checks)
}

/// Waits for the GPU, prints the wgpu error count and turns errors and FAILED rows into `Err`.
fn finish(gpu: &Gpu, failed_checks: usize) -> Result<(), String> {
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
