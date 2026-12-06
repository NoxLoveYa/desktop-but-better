//! Check A of `docs/liquid-glass-look.md`: the edge profile of the default look on the flat
//! backdrop, against the bands measured on the macOS 27 dock.
//!
//! The glass is rendered here with `GlassParams::default()` (appearance 0.5, light scheme),
//! whatever `--set` says, so the check guards the default look.
//!
//! After the bands it prints the same profile from the CPU replica of the fragment
//! (`diagnose::flat_composite`) next to the GPU values; a cell off by more than 1.5 levels fails.

use super::diagnose;
use dbb_glass::{GlassParams, Gpu, Rect};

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

/// The rendered glass on the flat backdrop and where its edges are, in pixels of the image.
struct Frame {
    image: Vec<u8>,
    width: u32,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    cx: i32,
    cy: i32,
    radius: f32,
}

/// The green level of pixel (`x`, `y`) of an RGBA image `width` wide.
fn green(img: &[u8], width: u32, x: i32, y: i32) -> f32 {
    f32::from(img[((y as u32 * width + x as u32) * 4 + 1) as usize])
}

/// The top-left arc at 45 degrees, same walk as `print_edge_profiles`.
const DIAG: f32 = std::f32::consts::FRAC_1_SQRT_2;

impl Frame {
    fn new(image: Vec<u8>, rect: Rect, width: u32, params: &GlassParams) -> Self {
        let margin = params.resolve().margin as i32;
        let (x0, y0) = (rect.x + margin, rect.y + margin);
        let (gw, gh) = (params.size_px[0] as i32, params.size_px[1] as i32);
        Self {
            image,
            width,
            x0,
            y0,
            x1: x0 + gw - 1,
            y1: y0 + gh - 1,
            cx: x0 + gw / 2,
            cy: y0 + gh / 2,
            radius: params.corner_radius_px,
        }
    }

    fn at(&self, x: i32, y: i32) -> f32 {
        green(&self.image, self.width, x, y)
    }

    // k >= 0: pixels inside the edge (k = 0 is the first inside pixel); k < 0 outside.
    fn top(&self, k: i32) -> f32 {
        self.at(self.cx, self.y0 + k)
    }

    fn bottom(&self, k: i32) -> f32 {
        self.at(self.cx, self.y1 - k)
    }

    fn left(&self, k: i32) -> f32 {
        self.at(self.x0 + k, self.cy)
    }

    fn right(&self, k: i32) -> f32 {
        self.at(self.x1 - k, self.cy)
    }

    fn arc(&self, k: i32) -> f32 {
        let r = self.radius - k as f32 - 0.5;
        self.at(
            (self.x0 as f32 + self.radius - r * DIAG) as i32,
            (self.y0 as f32 + self.radius - r * DIAG) as i32,
        )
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
    let frame = Frame::new(image, rect, width, &params);
    let base = green(backdrop, width, frame.cx, frame.cy);
    let body = frame.at(frame.cx, frame.cy);

    let rows = band_rows(&frame, base, body);
    let mut failures = print_bands(&rows, &frame, base, body);
    failures += print_replica(&frame, &params, base);
    failures
}

const LEVELS: &str = "levels over centre";
const OF_CENTRE: &str = "x centre";
const OF_BACKDROP: &str = "x backdrop";

fn push_row(
    rows: &mut Vec<Row>,
    place: &'static str,
    k: i32,
    measured: f32,
    lo: f32,
    hi: f32,
    unit: &'static str,
) {
    rows.push(Row {
        place,
        k: k.to_string(),
        measured,
        lo,
        hi,
        unit,
    });
}

/// The measured rows of the bands: hairlines and glow, dark line, arc, shadow.
fn band_rows(frame: &Frame, base: f32, body: f32) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    glow_rows(&mut rows, frame, body);
    dark_line_rows(&mut rows, frame, body);
    outside_rows(&mut rows, frame, base);
    rows
}

/// Bright hairlines and glow, top and bottom.
fn glow_rows(rows: &mut Vec<Row>, frame: &Frame, body: f32) {
    for (k, lo, hi) in [
        (0, 55.0, 95.0),
        (1, 25.0, 55.0),
        (2, 4.0, 22.0),
        (4, 2.0, 12.0),
        (15, -2.0, 3.0),
    ] {
        push_row(rows, "top middle", k, frame.top(k) - body, lo, hi, LEVELS);
    }
    for (k, lo, hi) in [(0, 55.0, 95.0), (1, 25.0, 55.0)] {
        push_row(
            rows,
            "bottom middle",
            k,
            frame.bottom(k) - body,
            lo,
            hi,
            LEVELS,
        );
    }
    for k in 3..=6 {
        push_row(
            rows,
            "bottom middle",
            k,
            frame.bottom(k) - body,
            4.0,
            16.0,
            LEVELS,
        );
    }
}

/// Dark line on the sides, and the arc at 45 degrees between the side and the top.
fn dark_line_rows(rows: &mut Vec<Row>, frame: &Frame, body: f32) {
    for (k, lo, hi) in [(0, 0.40, 0.85), (1, 0.75, 1.0), (2, 0.95, 1.02)] {
        push_row(
            rows,
            "left middle",
            k,
            frame.left(k) / body,
            lo,
            hi,
            OF_CENTRE,
        );
        push_row(
            rows,
            "right middle",
            k,
            frame.right(k) / body,
            lo,
            hi,
            OF_CENTRE,
        );
    }
    // Arc at 45 degrees: between the side and the top.
    push_row(
        rows,
        "top-left arc 45 deg",
        0,
        frame.arc(0),
        frame.left(0),
        frame.top(0),
        "levels (absolute)",
    );
}

/// Outside: dark line and shadow.
fn outside_rows(rows: &mut Vec<Row>, frame: &Frame, base: f32) {
    push_row(
        rows,
        "sides, outside",
        -1,
        frame.left(-1) / base,
        0.70,
        0.95,
        OF_BACKDROP,
    );
    push_row(
        rows,
        "sides, outside",
        -1,
        frame.right(-1) / base,
        0.70,
        0.95,
        OF_BACKDROP,
    );
    for (k, lo, hi) in [(-3, 0.90, 0.98), (-8, 0.94, 0.995), (-16, 0.985, 1.0)] {
        push_row(
            rows,
            "below, outside",
            k,
            frame.bottom(k) / base,
            lo,
            hi,
            OF_BACKDROP,
        );
    }
    for (k, lo, hi) in [(-3, 0.94, 1.0), (-12, 0.985, 1.0)] {
        push_row(
            rows,
            "above, outside",
            k,
            frame.top(k) / base,
            lo,
            hi,
            OF_BACKDROP,
        );
    }
}

/// Prints the band table and the bottom-vs-top rows. Returns the number of failed rows.
fn print_bands(rows: &[Row], frame: &Frame, base: f32, body: f32) -> usize {
    let mut failures = 0;
    println!(
        "\n## Check A: edge profile on the flat backdrop, default look (centre level G {body}, backdrop G {base})\n"
    );
    println!("| where | k | measured | band | unit | result |");
    println!("|---|---|---|---|---|---|");
    for row in rows {
        let verdict = if row.pass() { "PASS" } else { "FAIL" };
        failures += usize::from(!row.pass());
        println!(
            "| {} | {} | {:.3} | [{}, {}] | {} | {verdict} |",
            row.place, row.k, row.measured, row.lo, row.hi, row.unit
        );
    }
    // Bottom glow at least the top glow at the same k.
    for k in 3..=6 {
        let (b, t) = (frame.bottom(k) - body, frame.top(k) - body);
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
    failures
}

/// Prints the CPU replica next to the GPU values. Returns the number of cells off by more than
/// `REPLICA_TOLERANCE`.
fn print_replica(frame: &Frame, params: &GlassParams, base: f32) -> usize {
    let (x0, y0, y1, cx, cy) = (frame.x0, frame.y0, frame.y1, frame.cx, frame.cy);
    let (radius, diag) = (frame.radius, DIAG);
    // The same profile from the CPU replica of the fragment (checks/diagnose.rs), in levels over the
    // backdrop, next to the GPU: a difference beyond 8-bit rounding means the shader no longer
    // computes the documented formulas.
    let (gcx, gcy) = (cx as f32, cy as f32);
    let level = base / 255.0;
    let cell = |x: i32, y: i32| {
        let pos = [x as f32 + 0.5 - gcx, y as f32 + 0.5 - gcy];
        (
            frame.at(x, y),
            255.0 * diagnose::flat_composite(params, level, pos),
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
    println!(
        "Check A, CPU replica vs GPU: {} of {cells} cells within {REPLICA_TOLERANCE} levels, largest difference {worst:.2} levels",
        cells - off
    );
    off
}
