//! GPU tests of the blur chain: every source row and column must reach the output with the
//! same weight at every decimation, and the chain must read exactly the pixels
//! `blur::source_reads` says (which `Resolved::blur_reach_px` then covers).
//!
//! They fail when `Gpu::new` finds no adapter, because they must run on the owner's
//! machine. Every test also requires `gpu.error_count() == 0`.

use glass_shader::{
    blur::{source_reads, BlurChain},
    gpu::{Gpu, Rect},
    params::GlassParams,
};

const SIZE: u32 = 768;
/// Region of the energy test: large enough for a sigma 40 line to stay inside it.
const REGION: Rect = Rect {
    x: 192,
    y: 192,
    w: 384,
    h: 384,
};

/// Tolerance on the spread of the energy a 1-px line keeps when it moves by one row (or
/// column), (max - min) / mean over 8 positions. With the fix the only spread left is the
/// 8-bit rounding of the passes, which the pseudo-random brightness along the line averages
/// out (see the printed values). Before it, 2 of every 4 rows kept nothing at quarter
/// resolution.
const ENERGY_SPREAD: f64 = 0.01;
/// The level of that energy against the brightness of the line inside the region. Loose, it
/// only has to catch a chain that keeps (almost) nothing: the blur also moves a little
/// energy in and out across the region's side edges, and at sigma 35 and above the 8-bit
/// output rounds the sub-half-level tails of a single line to 0 (about 8 % of its energy,
/// the same at every position, so it does not touch the spread).
const ENERGY_LEVEL: std::ops::RangeInclusive<f64> = 0.85..=1.05;

/// Blurs `rgba` (SIZE x SIZE) over `region`; returns the chain output and its size.
fn blur(gpu: &Gpu, rgba: &[u8], region: Rect, sigma: f32, decimation: u32) -> (Vec<u8>, [u32; 2]) {
    let backdrop = gpu.upload_rgba8("blur test backdrop", rgba, SIZE, SIZE);
    let chain = BlurChain::new(gpu, &backdrop, region, sigma, decimation);
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    chain.encode(&mut encoder, None);
    gpu.queue.submit([encoder.finish()]);
    let out = chain.output();
    (gpu.read_rgba8(out), [out.width(), out.height()])
}

/// Brightness of the test line at position `p` along it: pseudo-random between 128 and 255,
/// so the rounding errors of the 8-bit passes average out along the line.
fn brightness(p: u32) -> u8 {
    128 + ((p * 37 + p / 7 * 11) % 128) as u8
}

/// A black backdrop with a 1-px line at `index` across it (a row, or a column when
/// `vertical`).
fn line_backdrop(index: u32, vertical: bool) -> Vec<u8> {
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    for p in 0..SIZE {
        let (x, y) = if vertical { (index, p) } else { (p, index) };
        let at = ((y * SIZE + x) * 4) as usize;
        let b = brightness(p);
        rgba[at..at + 4].copy_from_slice(&[b, b, b, 255]);
    }
    rgba
}

/// Energy of the blurred line in full-resolution units (an output pixel stands for
/// `decimation` squared source pixels), divided by the brightness of the line inside the
/// region: 1.0 means nothing was lost.
fn kept_energy(out: &[u8], decimation: u32, vertical: bool) -> f64 {
    let sum: u64 = out
        .as_chunks::<4>()
        .0
        .iter()
        .map(|px| u64::from(px[0]))
        .sum();
    let along = if vertical {
        REGION.y as u32..REGION.y as u32 + REGION.h
    } else {
        REGION.x as u32..REGION.x as u32 + REGION.w
    };
    let line: u64 = along.map(|p| u64::from(brightness(p))).sum();
    sum as f64 * f64::from(decimation * decimation) / line as f64
}

#[test]
fn a_one_pixel_line_keeps_the_same_energy_on_every_row_and_column() {
    let gpu = Gpu::new(wgpu::Backends::PRIMARY).expect("these tests need a GPU adapter");
    // (decimation, sigma in full-resolution px): the audit's case (12 px at quarter
    // resolution), the automatic rule's ranges and their ends.
    let cases = [
        (1u32, 6.0f32),
        (2, 6.0),
        (2, 12.0),
        (4, 12.0),
        (4, 35.0),
        (8, 36.0),
        (8, 40.0),
    ];
    let mut failures = Vec::new();
    for (decimation, sigma) in cases {
        for vertical in [false, true] {
            // A line moved by one pixel across 8 positions covers every phase of the
            // decimation grid, in the middle of the region.
            let centre = if vertical { REGION.x } else { REGION.y } as u32 + REGION.h / 2;
            let energies: Vec<f64> = (0..8)
                .map(|k| {
                    let rgba = line_backdrop(centre + k, vertical);
                    let (out, size) = blur(&gpu, &rgba, REGION, sigma, decimation);
                    assert_eq!(size, [REGION.w / decimation, REGION.h / decimation]);
                    kept_energy(&out, decimation, vertical)
                })
                .collect();
            let (lo, hi) = energies
                .iter()
                .fold((f64::MAX, f64::MIN), |(lo, hi), &e| (lo.min(e), hi.max(e)));
            let spread = (hi - lo) / ((hi + lo) / 2.0);
            let axis = if vertical { "columns" } else { "rows" };
            eprintln!(
                "decimation {decimation} sigma {sigma} {axis}: energy {lo:.4}..{hi:.4}, spread {:.3} %",
                spread * 100.0
            );
            if spread > ENERGY_SPREAD || !energies.iter().all(|e| ENERGY_LEVEL.contains(e)) {
                failures.push(format!(
                    "decimation {decimation} sigma {sigma} {axis}: {energies:.4?}"
                ));
            }
        }
    }
    gpu.wait();
    assert_eq!(gpu.error_count(), 0, "wgpu reported errors");
    assert!(
        failures.is_empty(),
        "uneven energy:\n{}",
        failures.join("\n")
    );
}

/// White on one side of the backdrop: everything with `x < edge` (left), `x >= edge`
/// (right), `y < edge` (top) or `y >= edge` (bottom).
fn half_plane(side: &str, edge: i32) -> Vec<u8> {
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    for y in 0..SIZE as i32 {
        for x in 0..SIZE as i32 {
            let white = match side {
                "left" => x < edge,
                "right" => x >= edge,
                "top" => y < edge,
                _ => y >= edge,
            };
            let at = ((y as u32 * SIZE + x as u32) * 4) as usize;
            let value = if white { 255 } else { 0 };
            rgba[at..at + 4].copy_from_slice(&[value, value, value, 255]);
        }
    }
    rgba
}

/// The chain reads exactly `source_reads` and no further: a half plane of white ending just
/// outside it leaves the output black, and one that includes the outermost block changes
/// it. The kernel of 2 decimated px sigma has the heaviest last tap (radius = 3 sigma,
/// weight 0.0022 = 0.57 of an 8-bit level), so the 8-bit output can show the outermost
/// block.
#[test]
fn the_chain_reads_exactly_what_source_reads_says() {
    let gpu = Gpu::new(wgpu::Backends::PRIMARY).expect("these tests need a GPU adapter");
    let mut failures = Vec::new();
    for decimation in [2u32, 4, 8] {
        let d = decimation as i32;
        // Sizes that are not a multiple of the decimation: the chain rounds the region up.
        for (w, h) in [(160u32, 160u32), (157, 161), (161, 163)] {
            let region = Rect {
                x: 300,
                y: 300,
                w,
                h,
            };
            let sigma = 2.0 * decimation as f32;
            let reads = source_reads(region, sigma, decimation);
            assert_eq!(
                (reads.w, reads.h),
                (
                    w.next_multiple_of(decimation) + 2 * (reads.x.abs_diff(300)),
                    h.next_multiple_of(decimation) + 2 * (reads.y.abs_diff(300)),
                ),
                "reads are the rounded region grown by the pad"
            );
            // `edge` of each side: the first white column or row for a "just outside"
            // half plane, and `inner` for one that includes the outermost block.
            let right = reads.x + reads.w as i32;
            let bottom = reads.y + reads.h as i32;
            let sides = [
                ("left", reads.x, reads.x + d),
                ("right", right, right - d),
                ("top", reads.y, reads.y + d),
                ("bottom", bottom, bottom - d),
            ];
            for (side, outside, inner) in sides {
                let changed = |edge: i32| {
                    let (out, _) = blur(&gpu, &half_plane(side, edge), region, sigma, decimation);
                    out.as_chunks::<4>().0.iter().any(|px| px[0] != 0)
                };
                if changed(outside) {
                    failures.push(format!(
                        "decimation {decimation} {w}x{h} {side}: reads beyond {reads:?}"
                    ));
                }
                if !changed(inner) {
                    failures.push(format!(
                        "decimation {decimation} {w}x{h} {side}: does not read up to {reads:?}"
                    ));
                }
            }
        }
    }
    gpu.wait();
    assert_eq!(gpu.error_count(), 0, "wgpu reported errors");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn reach_covers_what_the_chain_reads_for_every_glass_size() {
    // The reach beyond the draw rect holds everything the chain reads, whatever the size is
    // modulo the decimation (the chain rounds its region up to a multiple of it).
    for decimation in [1u32, 2, 4, 8] {
        for extra in 0..8u32 {
            let params = GlassParams {
                size_px: [101.0 + extra as f32, 57.0 + extra as f32 * 3.0],
                shadow_opacity: 0.0,
                margin_px: 4,
                ..GlassParams::default()
            }
            .with_blur(2.0 * decimation as f32, decimation);
            let resolved = params.resolve();
            assert_eq!(resolved.decimation, decimation);
            let draw = params.draw_rect([400, 400]);
            let reads = source_reads(draw, resolved.chain_sigma_px(), resolved.decimation);
            let reach = resolved.blur_reach_px() as i32;
            let (right, bottom) = (
                reads.x + reads.w as i32 - (draw.x + draw.w as i32),
                reads.y + reads.h as i32 - (draw.y + draw.h as i32),
            );
            let (left, top) = (draw.x - reads.x, draw.y - reads.y);
            assert!(
                left.max(top).max(right).max(bottom) <= reach,
                "decimation {decimation} extra {extra}: reads {reads:?} beyond draw {draw:?} + {reach}"
            );
            // And it is tight: one pixel of safety, nothing more.
            assert_eq!(
                left.max(top).max(right).max(bottom) + 1,
                reach,
                "decimation {decimation} extra {extra}"
            );
        }
    }
}
