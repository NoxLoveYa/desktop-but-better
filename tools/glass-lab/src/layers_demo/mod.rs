//! `--layers`: demo scenes of the z-ordered glass renderer (`docs/glass-layers.md`), built
//! from procedural pixels only. Each scene is rendered in Composite mode (onto the backdrop)
//! and in Layer mode (a transparent window-sized layer, as a DirectComposition swap chain
//! needs), written to `out/layers/*.png`, and checked:
//!
//! * `dock`: a glass panel with five icon quads and a CPU-drawn label above it;
//! * `dock-button`: the same plus a glass button above the icons (glass over content and over
//!   glass) and a red badge above the button;
//! * `quad-below`: a striped quad below a glass item, which must show up refracted.
//!
//! The scene builders ([`Layout`]) are shared with the layer rows of the benchmark.

mod art;
mod checks;
mod layout;
mod render;
mod verify;

use std::path::Path;

use crate::{
    backdrop::Backdrop,
    gpu::Gpu,
    imageio::{self, Image},
    layers::{LayerPipelines, PrepareStats},
    params::GlassParams,
};
use checks::Report;
pub use layout::{composite_scene, layer_scene, Dock, Layout};
use render::Ctx;
use verify::check_scene;
pub const PANEL_Z: i32 = 0;
pub const ICONS_Z: i32 = 10;
pub const BUTTON_Z: i32 = 20;
/// The label and the badge sit above every glass item, so they must come out exact.
pub const LABEL_Z: i32 = 25;
pub const BADGE_Z: i32 = 30;
/// A quad under the glass of the `quad-below` scene.
const BELOW_Z: i32 = 0;
const BELOW_GLASS_Z: i32 = 10;

/// Px around the items' bounds that the layer window holds: the preview's bubble window is the
/// glass plus a 48 px stage, and the default draw margin is 18 px of it.
const WINDOW_STAGE_PX: u32 = 30;
const BUTTON_SIZE: [f32; 2] = [112.0, 56.0];
const BADGE_SIDE: f32 = 16.0;
const BADGE_INK: [u8; 3] = [255, 59, 48];
/// Check bands of test 15 of the design doc: the layer over the backdrop against Composite.
const LAYER_MAX_LEVELS: u8 = 2;
const LAYER_MEAN_LEVELS: f64 = 0.3;

/// The backdrop centre: where every demo puts its main glass.
pub fn centre_of(canvas: [u32; 2]) -> [i32; 2] {
    [(canvas[0] / 2) as i32, (canvas[1] / 2) as i32]
}

/// The scenes of `--layers` with the plan they must give (passes, dependent glass items).
const SCENES: [(&str, Layout, (u32, u32)); 3] = [
    ("dock", Layout::Dock(Dock::DEMO), (3, 0)),
    (
        "dock-button",
        Layout::Dock(Dock {
            button_z: Some(BUTTON_Z),
            badge: true,
            ..Dock::DEMO
        }),
        (6, 1),
    ),
    ("quad-below", Layout::QuadBelow, (4, 1)),
];

fn work_region(stats: &PrepareStats) -> String {
    stats
        .work_region
        .map_or("none".to_string(), |r| format!("{}x{}", r.w, r.h))
}

/// Renders, checks and saves every demo scene over one backdrop. Returns the number of FAILED
/// check rows.
pub fn run(
    gpu: &Gpu,
    bd: &Backdrop,
    texture: &wgpu::Texture,
    params: &GlassParams,
    out: &Path,
) -> Result<usize, String> {
    let dir = out.join("layers");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    println!("\n# layers demo: backdrop {} ({}x{})", bd.name, bd.w, bd.h);
    let ctx = Ctx {
        gpu,
        pipelines: LayerPipelines::new(&gpu.device, &gpu.queue),
        backdrop: texture,
        rgba: &bd.rgba,
        canvas: [bd.w, bd.h],
        params,
    };
    let mut report = Report::default();
    for (name, layout, expected_plan) in SCENES {
        let tag = format!("{}/{name}", bd.name);
        let composite = ctx.composite(layout, |_, _| {})?;
        let layer = ctx.layer(layout)?;
        check_scene(
            &ctx,
            &mut report,
            &tag,
            layout,
            expected_plan,
            &composite,
            &layer,
        )?;

        // PNGs: the Composite window, and the layer as straight alpha (PNG has no
        // premultiplied form).
        let window = composite.placed.window;
        let crop = Image {
            rgba: composite.pixels,
            w: bd.w,
            h: bd.h,
        }
        .crop(window);
        imageio::save_png(
            &dir.join(format!("{}-{name}-composite.png", bd.name)),
            &crop.rgba,
            crop.w,
            crop.h,
        )?;
        imageio::save_png(
            &dir.join(format!("{}-{name}-layer.png", bd.name)),
            &imageio::unpremultiply(&layer.pixels),
            window.w,
            window.h,
        )?;
    }
    println!(
        "wrote {}",
        std::fs::canonicalize(&dir).unwrap_or(dir).display()
    );
    Ok(report.failed)
}
