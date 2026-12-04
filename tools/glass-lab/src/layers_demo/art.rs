//! Procedural pixels for the layer demo scenes: app-like icons, a bitmap-font label and a
//! striped poster. All straight-alpha RGBA8 (`Alpha::Straight`), made in code so the demo
//! needs no image files and no asset licences.

use std::f32::consts::FRAC_1_SQRT_2;

/// Size of the label image in px; the demo draws it 1:1.
pub const LABEL_SIZE: [u32; 2] = [160, 20];
pub const LABEL_TEXT: &str = "LIQUID GLASS";
/// Straight-alpha colour of every lit label pixel (alpha 255, so the label is exact when it is
/// drawn 1:1 over anything).
pub const LABEL_INK: [u8; 4] = [24, 24, 28, 255];
/// Each font pixel is a square this many px wide.
const FONT_SCALE: u32 = 2;

/// 5x7 capitals for the letters of `LABEL_TEXT`.
const FONT: [(char, [&str; 7]); 8] = [
    (
        'L',
        [
            "#....", "#....", "#....", "#....", "#....", "#....", "#####",
        ],
    ),
    (
        'I',
        [
            "#####", "..#..", "..#..", "..#..", "..#..", "..#..", "#####",
        ],
    ),
    (
        'Q',
        [
            ".###.", "#...#", "#...#", "#...#", "#.#.#", "#..#.", ".##.#",
        ],
    ),
    (
        'U',
        [
            "#...#", "#...#", "#...#", "#...#", "#...#", "#...#", ".###.",
        ],
    ),
    (
        'D',
        [
            "####.", "#...#", "#...#", "#...#", "#...#", "#...#", "####.",
        ],
    ),
    (
        'G',
        [
            ".###.", "#...#", "#....", "#.###", "#...#", "#...#", ".###.",
        ],
    ),
    (
        'A',
        [
            ".###.", "#...#", "#...#", "#####", "#...#", "#...#", "#...#",
        ],
    ),
    (
        'S',
        [
            ".####", "#....", "#....", ".###.", "....#", "....#", "####.",
        ],
    ),
];

/// Top and bottom colour of each icon's background gradient, 0..1.
const PALETTE: [([f32; 3], [f32; 3]); 5] = [
    ([0.25, 0.55, 1.00], [0.05, 0.25, 0.85]),
    ([0.40, 0.85, 0.45], [0.10, 0.60, 0.30]),
    ([1.00, 0.70, 0.25], [0.95, 0.40, 0.10]),
    ([1.00, 0.45, 0.60], [0.80, 0.15, 0.40]),
    ([0.65, 0.50, 1.00], [0.35, 0.20, 0.80]),
];

fn saturate(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn to_u8(v: f32) -> u8 {
    (saturate(v) * 255.0).round() as u8
}

/// Signed distance to a rounded box centred at the origin (negative inside).
fn rounded_box(p: [f32; 2], half: [f32; 2], radius: f32) -> f32 {
    let q = [p[0].abs() - half[0] + radius, p[1].abs() - half[1] + radius];
    let outside = (q[0].max(0.0).powi(2) + q[1].max(0.0).powi(2)).sqrt();
    outside + q[0].max(q[1]).min(0.0) - radius
}

/// Signed distance of the white glyph of icon `kind` at `p` px from the icon centre, for an
/// icon `s` px on a side: a disc, a triangle, three bars, a ring and a diamond.
fn glyph_distance(kind: usize, p: [f32; 2], s: f32) -> f32 {
    let len = (p[0] * p[0] + p[1] * p[1]).sqrt();
    match kind % 5 {
        0 => len - 0.24 * s,
        1 => {
            // Apex up (y points down): three edge normals, the inradius pulls the edges in.
            let normals = [[0.0, 1.0], [-0.866_025_4, -0.5], [0.866_025_4, -0.5]];
            normals
                .iter()
                .map(|n| n[0] * p[0] + n[1] * p[1])
                .fold(f32::MIN, f32::max)
                - 0.17 * s
        }
        2 => [0.20, 0.30, 0.14]
            .iter()
            .enumerate()
            .map(|(i, half_h)| {
                let cx = (i as f32 - 1.0) * 0.16 * s;
                rounded_box([p[0] - cx, p[1]], [0.05 * s, half_h * s], 0.05 * s)
            })
            .fold(f32::MAX, f32::min),
        3 => (len - 0.22 * s).abs() - 0.055 * s,
        _ => (p[0].abs() + p[1].abs()) * FRAC_1_SQRT_2 - 0.2 * s,
    }
}

/// A `side` x `side` icon: a rounded square with a vertical gradient and a white glyph, the
/// corners transparent (anti-aliased).
pub fn icon_rgba(index: usize, side: u32) -> Vec<u8> {
    let s = side as f32;
    let (top, bottom) = PALETTE[index % PALETTE.len()];
    let mut out = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let p = [x as f32 + 0.5 - s / 2.0, y as f32 + 0.5 - s / 2.0];
            let mask = saturate(0.5 - rounded_box(p, [s / 2.0; 2], 0.25 * s));
            let t = (y as f32 + 0.5) / s;
            let glyph = saturate(0.5 - glyph_distance(index, p, s)) * 0.95;
            for c in 0..3 {
                out.push(to_u8(mix(mix(top[c], bottom[c], t), 1.0, glyph)));
            }
            out.push(to_u8(mask));
        }
    }
    out
}

/// `LABEL_TEXT` in the bitmap font, `LABEL_SIZE`, centred; lit pixels are `LABEL_INK`, the
/// rest fully transparent. Stands in for DirectWrite output.
pub fn label_rgba() -> Vec<u8> {
    let [w, h] = LABEL_SIZE;
    let mut out = vec![0u8; (w * h * 4) as usize];
    let advance = 6 * FONT_SCALE;
    let text_w = LABEL_TEXT.chars().count() as u32 * advance - FONT_SCALE;
    let (x0, y0) = ((w - text_w) / 2, (h - 7 * FONT_SCALE) / 2);
    for (i, ch) in LABEL_TEXT.chars().enumerate() {
        let Some((_, rows)) = FONT.iter().find(|(c, _)| *c == ch) else {
            continue;
        };
        for (row, line) in rows.iter().enumerate() {
            for (col, bit) in line.bytes().enumerate() {
                if bit != b'#' {
                    continue;
                }
                for dy in 0..FONT_SCALE {
                    for dx in 0..FONT_SCALE {
                        let x = x0 + i as u32 * advance + col as u32 * FONT_SCALE + dx;
                        let y = y0 + row as u32 * FONT_SCALE + dy;
                        let at = ((y * w + x) * 4) as usize;
                        out[at..at + 4].copy_from_slice(&LABEL_INK);
                    }
                }
            }
        }
    }
    out
}

/// Opaque diagonal stripes with a dark grid: sharp, high-contrast detail, so the refraction
/// of content under glass is easy to see.
pub fn stripes_rgba(w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut c = if (x + y) / 14 % 2 == 0 {
                [255, 200, 40]
            } else {
                [40, 60, 200]
            };
            if x % 24 < 2 || y % 24 < 2 {
                c = [20, 20, 30];
            }
            out.extend_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_have_transparent_corners_and_an_opaque_body() {
        for index in 0..5 {
            let icon = icon_rgba(index, 56);
            assert_eq!(icon.len(), 56 * 56 * 4);
            assert_eq!(icon[3], 0, "corner pixel of icon {index}");
            let centre = (28 * 56 + 28) * 4;
            assert_eq!(icon[centre + 3], 255, "centre pixel of icon {index}");
        }
    }

    #[test]
    fn the_label_is_ink_or_nothing_and_stays_off_the_border() {
        let [w, h] = LABEL_SIZE;
        let label = label_rgba();
        let mut lit = 0;
        for (i, px) in label.as_chunks::<4>().0.iter().enumerate() {
            assert!(*px == LABEL_INK || *px == [0; 4], "pixel {i} is {px:?}");
            if px[3] == 255 {
                lit += 1;
                let (x, y) = (i as u32 % w, i as u32 / w);
                assert!((1..w - 1).contains(&x) && (1..h - 1).contains(&y));
            }
        }
        assert!(lit > 300, "{lit} lit pixels");
    }

    #[test]
    fn the_stripes_are_opaque() {
        assert!(stripes_rgba(30, 20)
            .as_chunks::<4>()
            .0
            .iter()
            .all(|px| px[3] == 255));
    }
}
