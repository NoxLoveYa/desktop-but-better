//! One glass and one icon over a striped backdrop, rendered headless to a PNG.
//!
//! The smallest complete use of the scene API: open a device, upload a backdrop, build a
//! [`Scene`], insert a glass item and a content quad above it, `prepare`, `encode`, read the
//! pixels back. A new user of the library starts from this file.
//!
//! ```text
//! cargo run -p dbb-glass --example render_png [-- OUT.png]
//! ```
//!
//! The default output is `crates/dbb-glass/out/example.png` (git-ignored). The program prints
//! the adapter and `wgpu errors: N`, and exits with an error when N is not 0.

use std::path::PathBuf;

use dbb_glass::{
    wgpu, Alpha, Fill, GlassItem, GlassParams, Gpu, ItemKind, LayerPipelines, Quad, RectF, Scene,
    SceneOutput,
};

const WIDTH: u32 = 640;
const HEIGHT: u32 = 360;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let gpu = Gpu::new(wgpu::Backends::PRIMARY)?;
    println!("adapter: {} ({:?})", gpu.info.name, gpu.info.backend);

    // The backdrop is what the glass refracts. Composite mode draws onto a copy of it.
    let backdrop = gpu.upload_rgba8("backdrop", &stripes(WIDTH, HEIGHT), WIDTH, HEIGHT);
    let target = gpu.target("target", WIDTH, HEIGHT);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    dbb_glass::gpu::copy_full(&mut encoder, &backdrop, &target);
    gpu.queue.submit([encoder.finish()]);

    // Pipelines are built once per device; scenes share them.
    let pipelines = LayerPipelines::new(&gpu.device, &gpu.queue);
    let mut scene = Scene::new(
        &gpu,
        &pipelines,
        &backdrop,
        SceneOutput::Composite {
            target: target.clone(),
        },
    );

    // A glass at z 0, centred on the canvas. Everything below it is refracted.
    let params = GlassParams {
        size_px: [360.0, 120.0],
        corner_radius_px: 40.0,
        ..GlassParams::default()
    };
    scene.insert(
        0,
        ItemKind::Glass(GlassItem {
            centre: [(WIDTH / 2) as i32, (HEIGHT / 2) as i32],
            params,
        }),
    );

    // An icon at z 10, above the glass, so it stays sharp.
    let icon = scene.add_image(&gpu, &disc_icon(64), 64, 64, Alpha::Straight)?;
    scene.insert(
        10,
        ItemKind::Quad(Quad {
            rect: RectF {
                x: 288.0,
                y: 148.0,
                w: 64.0,
                h: 64.0,
            },
            corner_radius_px: 14.0,
            fill: Fill::Solid([1.0; 4]),
            image: Some(icon),
            opacity: 1.0,
        }),
    );

    // `prepare` is false when nothing changed since the last frame; the first one is true.
    if scene.prepare(&gpu)? {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        scene.encode_composite(&mut encoder, None);
        gpu.queue.submit([encoder.finish()]);
    }
    // A second `prepare` finds nothing to do: an idle application draws nothing.
    assert!(!scene.prepare(&gpu)?, "an unchanged scene must not redraw");

    save_png(&gpu, &target)?;

    println!("wgpu errors: {}", gpu.error_count());
    if gpu.error_count() > 0 {
        return Err("wgpu reported errors".into());
    }
    Ok(())
}

/// Reads `target` back and writes it to the output path.
fn save_png(gpu: &Gpu, target: &wgpu::Texture) -> Result<(), Box<dyn std::error::Error>> {
    let path = out_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    image::save_buffer(
        &path,
        &gpu.read_rgba8(target),
        WIDTH,
        HEIGHT,
        image::ColorType::Rgba8,
    )?;
    println!("wrote {}", path.display());
    Ok(())
}

/// The first argument, or `out/example.png` next to the crate's `Cargo.toml`.
fn out_path() -> PathBuf {
    std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("out/example.png"))
}

/// Opaque diagonal stripes over a vertical gradient: fine detail, so the blur and the lens
/// of the glass are easy to see.
fn stripes(w: u32, h: u32) -> Vec<u8> {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let band = ((x + y) / 24) % 2 == 0;
            let shade = 70 + (y * 110 / h) as u8;
            let (r, g, b) = if band {
                (shade, shade / 2 + 40, 200 - shade / 2)
            } else {
                (230 - shade / 2, 200, shade / 2 + 40)
            };
            rgba.extend_from_slice(&[r, g, b, 255]);
        }
    }
    rgba
}

/// An orange disc with an anti-aliased edge, straight alpha (`Alpha::Straight`).
fn disc_icon(size: u32) -> Vec<u8> {
    let centre = size as f32 / 2.0;
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let d = (x as f32 + 0.5 - centre).hypot(y as f32 + 0.5 - centre);
            let coverage = (centre - 4.0 - d + 0.5).clamp(0.0, 1.0);
            rgba.extend_from_slice(&[255, 140, 40, (coverage * 255.0).round() as u8]);
        }
    }
    rgba
}
