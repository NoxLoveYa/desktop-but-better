//! The default run of one backdrop: the reference / final / transparent / compare PNGs, the
//! layer sanity rows, and checks A (edge profile) and D (blur self-tests).

use crate::{
    backdrop,
    checks::{blur::blur_checks, edge},
    cli::Args,
    gpu::{Gpu, Rect},
    imageio::{self, Image},
    params::{GlassParams, RefParams},
    render,
};
pub(crate) fn render_set(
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
        failed_checks += edge::run(gpu, texture, &bd.rgba, bd.w, centre);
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
