use std::path::PathBuf;

use super::*;

mod audio;
mod launcher;
mod media;
mod peripherals;
mod sheet;
mod stats;

/// Where the glyph sheet goes: `<workspace>/target/glyph-sheet.png`.
fn sheet_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join("glyph-sheet.png")
}

#[test]
fn every_glyph_has_solid_and_soft_pixels_and_an_empty_border() {
    for glyph in Glyph::ALL {
        for px in [16u32, 24, 48, 96] {
            let c = coverage(glyph, px);
            let n = px as usize;
            assert_eq!(c.len(), n * n);
            // A centred 2.4-unit stroke at 16 px straddles two pixels at 80 % each.
            assert!(c.iter().any(|&v| v > 190), "{glyph:?} {px}: nothing solid");
            assert!(
                c.iter().any(|&v| v > 0 && v < 255),
                "{glyph:?} {px}: no antialiased edge"
            );
            let border = (0..n).flat_map(|i| [i, (n - 1) * n + i, i * n, i * n + n - 1]);
            for i in border {
                assert_eq!(c[i], 0, "{glyph:?} {px}: ink on the border at {i}");
            }
        }
    }
}

#[test]
fn glyphs_differ_from_each_other() {
    let all: Vec<Vec<u8>> = Glyph::ALL.iter().map(|&g| coverage(g, 24)).collect();
    for i in 0..all.len() {
        for j in i + 1..all.len() {
            assert_ne!(
                all[i],
                all[j],
                "{:?} and {:?} look the same",
                Glyph::ALL[i],
                Glyph::ALL[j]
            );
        }
    }
}

#[test]
fn the_ink_follows_the_size() {
    // Twice the side is four times the area, within the antialiasing error.
    for glyph in Glyph::ALL {
        let ink = |px| {
            coverage(glyph, px)
                .iter()
                .map(|&v| f32::from(v))
                .sum::<f32>()
                / 255.0
        };
        let ratio = ink(96) / ink(48);
        assert!((ratio - 4.0).abs() < 0.3, "{glyph:?}: {ratio}");
    }
}

#[test]
fn turned_glyphs_are_turned_copies() {
    // A chevron right turned by a quarter turn is the chevron down: transposed and mirrored.
    let (right, down) = (
        coverage(Glyph::ChevronRight, 48),
        coverage(Glyph::ChevronDown, 48),
    );
    let n = 48usize;
    for y in 0..n {
        for x in 0..n {
            let (turned_x, turned_y) = (n - 1 - y, x);
            let a = i32::from(right[y * n + x]);
            let b = i32::from(down[turned_y * n + turned_x]);
            assert!((a - b).abs() <= 2, "({x},{y}): {a} vs {b}");
        }
    }
}

#[test]
fn rasterize_makes_white_with_coverage_alpha() {
    let img = rasterize(Glyph::Gear, 32).unwrap();
    assert_eq!(img.size, [32, 32]);
    assert_eq!(img.rgba.len(), 32 * 32 * 4);
    assert!(img.rgba.chunks(4).all(|p| p[..3] == [255, 255, 255]));
    assert!(rasterize(Glyph::Gear, 0).is_none());
}

// ---- the glyph sheet ----

const BG: [u8; 3] = [30, 32, 38];

struct Canvas {
    w: usize,
    h: usize,
    rgb: Vec<u8>,
}

impl Canvas {
    fn new(w: usize, h: usize, color: [u8; 3]) -> Self {
        Self {
            w,
            h,
            rgb: color.iter().copied().cycle().take(w * h * 3).collect(),
        }
    }

    fn fill(&mut self, x: usize, y: usize, w: usize, h: usize, color: [u8; 3]) {
        for yy in y..(y + h).min(self.h) {
            for xx in x..(x + w).min(self.w) {
                self.rgb[(yy * self.w + xx) * 3..][..3].copy_from_slice(&color);
            }
        }
    }

    /// Draws a white-with-alpha image tinted `color`, at `opacity`, with its top-left at (x, y).
    fn blend(&mut self, img: &[u8], size: [u32; 2], at: [i32; 2], color: [u8; 3], opacity: f32) {
        for iy in 0..size[1] as i32 {
            for ix in 0..size[0] as i32 {
                let (x, y) = (at[0] + ix, at[1] + iy);
                if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
                    continue;
                }
                let a = f32::from(img[((iy as u32 * size[0] + ix as u32) * 4 + 3) as usize])
                    / 255.0
                    * opacity;
                let px = &mut self.rgb[(y as usize * self.w + x as usize) * 3..][..3];
                for c in 0..3 {
                    px[c] = (f32::from(px[c]) * (1.0 - a) + f32::from(color[c]) * a).round() as u8;
                }
            }
        }
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// An RGB PNG with stored (uncompressed) deflate blocks: enough for a test picture, with no
/// image dependency.
fn png_rgb(w: usize, h: usize, rgb: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity((w * 3 + 1) * h);
    for row in rgb.chunks(w * 3) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    let mut z = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (i, block) in blocks.iter().enumerate() {
        z.push(u8::from(i + 1 == blocks.len()));
        z.extend_from_slice(&(block.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(block.len() as u16)).to_le_bytes());
        z.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());

    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc32(&body).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    out
}

#[test]
fn png_writer_matches_a_known_crc() {
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    let png = png_rgb(2, 1, &[0, 0, 0, 255, 255, 255]);
    assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
}

#[test]
fn the_battery_fill_grows_by_fifths_and_a_mark_is_drawn_over_it() {
    let ink = |g: Glyph| coverage(g, 96).iter().map(|&v| u32::from(v)).sum::<u32>();
    let plain = [
        Glyph::Battery1,
        Glyph::Battery2,
        Glyph::Battery3,
        Glyph::Battery4,
        Glyph::Battery5,
    ]
    .map(ink);
    assert!(
        plain.windows(2).all(|w| w[0] < w[1]),
        "each step fills more: {plain:?}"
    );
    // The steps add the same amount of ink (a fifth of the fill each), within the antialiasing error.
    let steps: Vec<i64> = plain
        .windows(2)
        .map(|w| i64::from(w[1]) - i64::from(w[0]))
        .collect();
    assert!(
        steps.iter().all(|s| (s - steps[0]).abs() * 50 < steps[0]),
        "{steps:?}"
    );
    // The empty alert battery has less ink than any filled one.
    assert!(ink(Glyph::BatteryCritical) < plain[0]);
    // The terminal sits on the right: the rightmost ink column is in the right tenth of the image.
    let c = coverage(Glyph::Battery3, 96);
    let right = (0..96)
        .rev()
        .find(|&x| (0..96).any(|y| c[y * 96 + x] > 128))
        .unwrap();
    assert!(right >= 86, "the terminal reaches the right: {right}");
    // Charging and plugged variants differ from the plain one of the same fill.
    for (plain, marked) in [
        (Glyph::Battery5, Glyph::BatteryCharging5),
        (Glyph::Battery5, Glyph::BatteryPlugged),
        (Glyph::Battery2, Glyph::BatteryCharging2),
    ] {
        assert_ne!(coverage(plain, 96), coverage(marked, 96), "{marked:?}");
    }
    // The mark and its gap stay inside the outline: the top of the ink is the outline's.
    let top = |g: Glyph| {
        let c = coverage(g, 96);
        (0..96)
            .find(|&y| (0..96).any(|x| c[y * 96 + x] > 128))
            .unwrap()
    };
    for marked in [
        Glyph::BatteryCharging5,
        Glyph::BatteryPlugged,
        Glyph::BatteryCritical,
    ] {
        assert_eq!(
            top(marked),
            top(Glyph::Battery5),
            "{marked:?} stays inside the outline"
        );
    }
}

#[test]
fn the_brightness_disc_is_filled_on_the_left_and_outlined_on_the_right() {
    let px = 96usize;
    let c = coverage(Glyph::Brightness, px as u32);
    // The disc is within 5 of 24 units of the centre: columns and rows 30 to 66 hold it, the rays lie outside.
    let ink = |x0: usize, x1: usize| -> u32 {
        (30..66)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .map(|(x, y)| u32::from(c[y * px + x]))
            .sum()
    };
    let (left, right) = (ink(30, 48), ink(48, 66));
    assert!(left > right * 3 / 2, "left {left}, right {right}");
    // The right half is hollow at its centre of mass.
    assert!(c[px / 2 * px + 60] < 64);
    // The left half is solid.
    assert!(c[px / 2 * px + 36] > 190);
}

#[test]
fn the_windows_glyph_is_four_equal_squares_with_a_gap_between() {
    let px = 48usize;
    let c = coverage(Glyph::Windows, px as u32);
    let ink = |x0: usize, x1: usize, y0: usize, y1: usize| -> u32 {
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .map(|(x, y)| u32::from(c[y * px + x]))
            .sum()
    };
    let h = px / 2;
    let quads = [
        ink(0, h, 0, h),
        ink(h, px, 0, h),
        ink(0, h, h, px),
        ink(h, px, h, px),
    ];
    assert!(
        quads[0] > 0 && quads.iter().all(|&q| q == quads[0]),
        "{quads:?}"
    );
    // The gap between the squares is empty: the middle column and row of pixels carry no full ink.
    let mid = px / 2;
    assert!((0..px).all(|i| c[i * px + mid] < 128 && c[mid * px + i] < 128));
}
