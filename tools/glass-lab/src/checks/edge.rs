//! Check A of `docs/liquid-glass-look.md`: the edge profile of the default look on the flat
//! backdrop, against the bands measured on the macOS 27 dock.
//!
//! The glass is rendered here with `GlassParams::default()` (appearance 0.5, light scheme),
//! whatever `--set` says, so the check guards the default look.
//!
//! After the bands it prints the same profile from the CPU replica of the fragment
//! (`diagnose::flat_composite`) next to the GPU values; a cell off by more than 1.5 levels fails.

use super::diagnose;
use dbb_glass::{GlassParams, Gpu};

use crate::render::composite;

/// Largest accepted difference between the GPU and the CPU replica of the fragment, in 8-bit
/// levels: rounding of the premultiplied target and of the blend.
const REPLICA_TOLERANCE: f32 = 1.5;

/// One measured value with its band.
struct Row {
    place: &'static str,
    k: String,
    measured: f32,
    lo: f32,
    hi: f32,
    /// How the value is expressed: levels above the glass centre, ratio to the glass centre,
    /// or ratio to the backdrop.
    unit: &'static str,
}

impl Row {
    fn pass(&self) -> bool {
        (self.lo..=self.hi).contains(&self.measured)
    }
}

/// Renders the default glass on `backdrop` (flat) and prints the table. Returns the number of
/// failed rows.
pub fn run(
    gpu: &Gpu,
    texture: &wgpu::Texture,
    backdrop: &[u8],
    width: u32,
    centre: [i32; 2],
) -> usize {
    let params = GlassParams::default();
    let (image, rect) = composite(gpu, texture, centre, &params, None);
    let margin = params.resolve().margin as i32;
    let (x0, y0) = (rect.x + margin, rect.y + margin);
    let (gw, gh) = (params.size_px[0] as i32, params.size_px[1] as i32);
    let (x1, y1) = (x0 + gw - 1, y0 + gh - 1);
    let (cx, cy) = (x0 + gw / 2, y0 + gh / 2);

    let green = |img: &[u8], x: i32, y: i32| {
        f32::from(img[((y as u32 * width + x as u32) * 4 + 1) as usize])
    };
    let at = |x: i32, y: i32| green(&image, x, y);
    let base = green(backdrop, cx, cy);
    let body = at(cx, cy);

    // k >= 0: pixels inside the edge (k = 0 is the first inside pixel); k < 0 outside.
    let top = |k: i32| at(cx, y0 + k);
    let bottom = |k: i32| at(cx, y1 - k);
    let left = |k: i32| at(x0 + k, cy);
    let right = |k: i32| at(x1 - k, cy);
    // The top-left arc at 45 degrees, same walk as `print_edge_profiles`.
    let radius = params.corner_radius_px;
    let diag = std::f32::consts::FRAC_1_SQRT_2;
    let arc = |k: i32| {
        let r = radius - k as f32 - 0.5;
        at(
            (x0 as f32 + radius - r * diag) as i32,
            (y0 as f32 + radius - r * diag) as i32,
        )
    };

    let mut rows: Vec<Row> = Vec::new();
    let mut add = |place, k: i32, measured, lo, hi, unit| {
        rows.push(Row {
            place,
            k: k.to_string(),
            measured,
            lo,
            hi,
            unit,
        });
    };
    const LEVELS: &str = "levels over centre";
    const OF_CENTRE: &str = "x centre";
    const OF_BACKDROP: &str = "x backdrop";

    // Bright hairlines and glow, top and bottom.
    for (k, lo, hi) in [
        (0, 55.0, 95.0),
        (1, 25.0, 55.0),
        (2, 4.0, 22.0),
        (4, 2.0, 12.0),
        (15, -2.0, 3.0),
    ] {
        add("top middle", k, top(k) - body, lo, hi, LEVELS);
    }
    for (k, lo, hi) in [(0, 55.0, 95.0), (1, 25.0, 55.0)] {
        add("bottom middle", k, bottom(k) - body, lo, hi, LEVELS);
    }
    for k in 3..=6 {
        add("bottom middle", k, bottom(k) - body, 4.0, 16.0, LEVELS);
    }
    // Dark line on the sides.
    for (k, lo, hi) in [(0, 0.40, 0.85), (1, 0.75, 1.0), (2, 0.95, 1.02)] {
        add("left middle", k, left(k) / body, lo, hi, OF_CENTRE);
        add("right middle", k, right(k) / body, lo, hi, OF_CENTRE);
    }
    // Arc at 45 degrees: between the side and the top.
    add(
        "top-left arc 45 deg",
        0,
        arc(0),
        left(0),
        top(0),
        "levels (absolute)",
    );
    // Outside: dark line and shadow.
    add(
        "sides, outside",
        -1,
        left(-1) / base,
        0.70,
        0.95,
        OF_BACKDROP,
    );
    add(
        "sides, outside",
        -1,
        right(-1) / base,
        0.70,
        0.95,
        OF_BACKDROP,
    );
    for (k, lo, hi) in [(-3, 0.90, 0.98), (-8, 0.94, 0.995), (-16, 0.985, 1.0)] {
        add("below, outside", k, bottom(k) / base, lo, hi, OF_BACKDROP);
    }
    for (k, lo, hi) in [(-3, 0.94, 1.0), (-12, 0.985, 1.0)] {
        add("above, outside", k, top(k) / base, lo, hi, OF_BACKDROP);
    }

    let mut failures = 0;
    println!(
        "\n## Check A: edge profile on the flat backdrop, default look (centre level G {body}, backdrop G {base})\n"
    );
    println!("| where | k | measured | band | unit | result |");
    println!("|---|---|---|---|---|---|");
    for row in &rows {
        let verdict = if row.pass() { "PASS" } else { "FAIL" };
        failures += usize::from(!row.pass());
        println!(
            "| {} | {} | {:.3} | [{}, {}] | {} | {verdict} |",
            row.place, row.k, row.measured, row.lo, row.hi, row.unit
        );
    }
    // Bottom glow at least the top glow at the same k.
    for k in 3..=6 {
        let (b, t) = (bottom(k) - body, top(k) - body);
        let verdict = if b >= t { "PASS" } else { "FAIL" };
        failures += usize::from(b < t);
        println!(
            "| bottom >= top | {k} | {b:.1} vs {t:.1} | b >= t | levels over centre | {verdict} |"
        );
    }
    println!(
        "Check A: {} of {} rows pass",
        rows.len() + 4 - failures,
        rows.len() + 4
    );

    // The same profile from the CPU replica of the fragment (checks/diagnose.rs), in levels over the
    // backdrop, next to the GPU: a difference beyond 8-bit rounding means the shader no longer
    // computes the documented formulas.
    let (gcx, gcy) = ((x0 + gw / 2) as f32, (y0 + gh / 2) as f32);
    let level = base / 255.0;
    let cell = |x: i32, y: i32| {
        let pos = [x as f32 + 0.5 - gcx, y as f32 + 0.5 - gcy];
        (
            at(x, y),
            255.0 * diagnose::flat_composite(&params, level, pos),
        )
    };
    type Walk = Box<dyn Fn(i32) -> (i32, i32)>;
    let places: [(&str, Walk); 4] = [
        ("top", Box::new(move |k| (cx, y0 + k))),
        ("bottom", Box::new(move |k| (cx, y1 - k))),
        ("left", Box::new(move |k| (x0 + k, cy))),
        (
            "top-left arc",
            Box::new(move |k| {
                let r = radius - k as f32 - 0.5;
                (
                    (x0 as f32 + radius - r * diag) as i32,
                    (y0 as f32 + radius - r * diag) as i32,
                )
            }),
        ),
    ];
    println!("\n### Check A: CPU replica vs GPU, levels over the backdrop (GPU / CPU)\n");
    println!(
        "| k | {} |",
        places
            .iter()
            .map(|(name, _)| *name)
            .collect::<Vec<_>>()
            .join(" | ")
    );
    println!("|---|{}", "---|".repeat(places.len()));
    let (mut cells, mut worst, mut off) = (0, 0f32, 0);
    for k in [-16, -12, -8, -3, -1, 0, 1, 2, 3, 4, 6, 8, 15] {
        let mut line = format!("| {k} |");
        for (_, walk) in &places {
            let (x, y) = walk(k);
            let (gpu, cpu) = cell(x, y);
            let diff = (gpu - cpu).abs();
            worst = worst.max(diff);
            cells += 1;
            off += usize::from(diff > REPLICA_TOLERANCE);
            line += &format!(" {:.0} / {:.1} |", gpu - base, cpu - base);
        }
        println!("{line}");
    }
    failures += off;
    println!(
        "Check A, CPU replica vs GPU: {} of {cells} cells within {REPLICA_TOLERANCE} levels, largest difference {worst:.2} levels",
        cells - off
    );
    failures
}
