//! Backdrop inputs: a procedural test pattern, or an image file.

pub const PATTERN_W: u32 = 1920;
pub const PATTERN_H: u32 = 1080;
pub const DEFAULT_WALLPAPER: &str = r"C:\Windows\Web\Wallpaper\Windows\img0.jpg";

pub struct Backdrop {
    pub name: &'static str,
    pub rgba: Vec<u8>,
    pub w: u32,
    pub h: u32,
}

struct Rng(u64);

impl Rng {
    fn next(&mut self, n: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as u32) % n
    }
}

struct Canvas {
    px: Vec<u8>,
    w: i32,
    h: i32,
}

impl Canvas {
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: [u8; 3]) {
        for yy in y.max(0)..(y + h).min(self.h) {
            for xx in x.max(0)..(x + w).min(self.w) {
                let i = ((yy * self.w + xx) * 4) as usize;
                self.px[i..i + 3].copy_from_slice(&c);
            }
        }
    }

    fn disc_rings(&mut self, cx: i32, cy: i32, radius: i32, ring: i32, a: [u8; 3], b: [u8; 3]) {
        for yy in (cy - radius).max(0)..(cy + radius).min(self.h) {
            for xx in (cx - radius).max(0)..(cx + radius).min(self.w) {
                let d = (((xx - cx).pow(2) + (yy - cy).pow(2)) as f32).sqrt();
                if d <= radius as f32 {
                    let i = ((yy * self.w + xx) * 4) as usize;
                    let c = if (d as i32 / ring) % 2 == 0 { a } else { b };
                    self.px[i..i + 3].copy_from_slice(&c);
                }
            }
        }
    }

    /// A card filled with text-like bars (random word lengths, 8 px high, 18 px pitch).
    fn text_card(&mut self, x: i32, y: i32, w: i32, h: i32, dark: bool, rng: &mut Rng) {
        let (paper, ink) = if dark {
            ([18, 20, 28], [240, 240, 235])
        } else {
            ([246, 245, 240], [12, 12, 14])
        };
        self.rect(x, y, w, h, paper);
        let mut ly = y + 14;
        while ly + 8 <= y + h - 10 {
            let mut lx = x + 14;
            let line_end = x + w - 14 - rng.next(80) as i32;
            while lx < line_end {
                let wl = (6 + rng.next(46) as i32).min(line_end - lx);
                self.rect(lx, ly, wl, 8, ink);
                lx += wl + 8;
            }
            ly += 18;
        }
    }
}

fn hsv(h: f32, s: f32, v: f32) -> [u8; 3] {
    let h = (h % 360.0) / 60.0;
    let (i, f) = (h.floor() as i32, h - h.floor());
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    let (r, g, b) = match i {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    [(r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8]
}

/// Colour gradient, grid, text-like cards, stripes and rings. The centre is dense on purpose:
/// the glass sits there and its refraction, dispersion and blur must be easy to see.
pub fn pattern(centre: [i32; 2]) -> Backdrop {
    let (w, h) = (PATTERN_W as i32, PATTERN_H as i32);
    let mut c = Canvas {
        px: vec![255; (w * h * 4) as usize],
        w,
        h,
    };
    for y in 0..h {
        for x in 0..w {
            let hue = x as f32 / w as f32 * 330.0;
            let val = 0.45 + 0.5 * (1.0 - y as f32 / h as f32);
            let mut col = hsv(hue, 0.7, val);
            if x % 40 < 2 || y % 40 < 2 {
                col = col.map(|v| v / 4);
            }
            if x % 200 < 3 || y % 200 < 3 {
                col = [250, 250, 250];
            }
            let i = ((y * w + x) * 4) as usize;
            c.px[i..i + 3].copy_from_slice(&col);
        }
    }

    let mut rng = Rng(0x5eed);
    for (x, y, cw, ch, dark) in [
        (80, 80, 500, 300, false),
        (1300, 100, 520, 260, true),
        (100, 700, 600, 280, true),
        (1250, 720, 560, 240, false),
    ] {
        c.text_card(x, y, cw, ch, dark, &mut rng);
    }

    let [cx, cy] = centre;
    // Straddle the glass edges so the refracted edge of a hard shape is visible.
    c.text_card(cx - 120, cy - 60, 450, 170, false, &mut rng);
    for i in 0..20 {
        let col = if i % 2 == 0 {
            [10, 10, 10]
        } else {
            [250, 250, 250]
        };
        c.rect(cx - 270 + i * 6, cy - 55, 6, 120, col);
    }
    c.disc_rings(cx + 120, cy - 95, 50, 6, [10, 10, 10], [250, 220, 40]);
    c.disc_rings(cx - 60, cy + 95, 45, 5, [240, 40, 40], [250, 250, 250]);
    for i in 0..16 {
        c.rect(cx + 40 + i * 8, cy + 108, 4, 40, [12, 12, 14]);
    }

    Backdrop {
        name: "pattern",
        rgba: c.px,
        w: PATTERN_W,
        h: PATTERN_H,
    }
}

/// Uniform mid grey: refraction and blur cannot change anything, so what is left in the
/// glass is the lighting alone (rim band, Fresnel, specular). Extra output, not in the brief.
pub fn flat() -> Backdrop {
    Backdrop {
        name: "lighting-flat",
        rgba: [118u8, 122, 130, 255].repeat((PATTERN_W * PATTERN_H) as usize),
        w: PATTERN_W,
        h: PATTERN_H,
    }
}

/// Uniform colour card, the preview's dark / light test cards.
fn flat_card(name: &'static str, rgb: [u8; 3]) -> Backdrop {
    Backdrop {
        name,
        rgba: [rgb[0], rgb[1], rgb[2], 255].repeat((PATTERN_W * PATTERN_H) as usize),
        w: PATTERN_W,
        h: PATTERN_H,
    }
}

/// Dark test card, (28, 30, 36): luma about 30 (check B).
pub fn flat_dark() -> Backdrop {
    flat_card("flat-dark", [28, 30, 36])
}

/// Light test card, (228, 230, 232): luma about 230 (check B).
pub fn flat_light() -> Backdrop {
    flat_card("flat-light", [228, 230, 232])
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

fn to_u8(c: [f32; 3]) -> [u8; 3] {
    c.map(|v| v.round().clamp(0.0, 255.0) as u8)
}

/// Distance from the point (`x`, `y`) to the segment `a`-`b`.
fn segment_distance(x: f32, y: f32, a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let t = (((x - a[0]) * dx + (y - a[1]) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    (x - (a[0] + t * dx)).hypot(y - (a[1] + t * dy))
}

/// The two thin light streaks of `night`: centre, direction in degrees (y down), half length.
const NIGHT_STREAKS: [([f32; 2], f32, f32); 2] = [
    ([960.0, 540.0], 35.0, 350.0),
    ([1010.0, 520.0], -40.0, 350.0),
];

/// Dark wallpaper (check B), 1920x1080: a vertical gradient (10, 12, 24) to (40, 30, 60), a soft
/// violet blob offset from the glass, 600 seeded stars of 1 to 2 px (value 180 to 255) and two
/// thin diagonal light streaks that cross the glass position, to see the refraction.
pub fn night() -> Backdrop {
    const BLOB_CENTRE: [f32; 2] = [1240.0, 360.0];
    const BLOB_RADIUS: f32 = 300.0;
    const BLOB_COLOUR: [f32; 3] = [90.0, 60.0, 140.0];
    const STREAK_COLOUR: [f32; 3] = [140.0, 130.0, 200.0];
    let (w, h) = (PATTERN_W as usize, PATTERN_H as usize);
    let mut px = vec![255u8; w * h * 4];
    let streaks = NIGHT_STREAKS.map(|(c, deg, half)| {
        let (s, k) = deg.to_radians().sin_cos();
        (
            [c[0] - k * half, c[1] - s * half],
            [c[0] + k * half, c[1] + s * half],
        )
    });
    for y in 0..h {
        let top = lerp3(
            [10.0, 12.0, 24.0],
            [40.0, 30.0, 60.0],
            y as f32 / (h - 1) as f32,
        );
        for x in 0..w {
            let (fx, fy) = (x as f32, y as f32);
            let d = (fx - BLOB_CENTRE[0]).hypot(fy - BLOB_CENTRE[1]) / BLOB_RADIUS;
            let mut c = lerp3(top, BLOB_COLOUR, 0.5 * (-d * d).exp());
            for (a, b) in &streaks {
                let k = (1.5 - segment_distance(fx, fy, *a, *b)).clamp(0.0, 1.0);
                if k > 0.0 {
                    c = [0, 1, 2].map(|i| c[i] + STREAK_COLOUR[i] * k);
                }
            }
            let i = (y * w + x) * 4;
            px[i..i + 3].copy_from_slice(&to_u8(c));
        }
    }
    let mut rng = Rng(0x57a2);
    for _ in 0..600 {
        let (x, y) = (rng.next(w as u32) as usize, rng.next(h as u32) as usize);
        let size = 1 + rng.next(2) as usize;
        let v = (180 + rng.next(76)) as u8;
        for yy in y..(y + size).min(h) {
            for xx in x..(x + size).min(w) {
                let i = (yy * w + xx) * 4;
                px[i..i + 3].copy_from_slice(&[v, v, v]);
            }
        }
    }
    Backdrop {
        name: "night",
        rgba: px,
        w: PATTERN_W,
        h: PATTERN_H,
    }
}

/// Dark diagonal 6 px lines under the glass of `daylight`: end points of the three driftwood
/// pieces.
const DRIFTWOOD: [([f32; 2], [f32; 2]); 3] = [
    ([820.0, 560.0], [1000.0, 640.0]),
    ([940.0, 550.0], [1120.0, 610.0]),
    ([860.0, 600.0], [1060.0, 575.0]),
];

/// Light wallpaper (check B), 1920x1080: the top half a sky gradient (110, 165, 225) to (230,
/// 238, 245), the bottom half sand (226, 212, 182) with noise of +-8 levels, a hazy horizon line
/// at y = h / 2 (crossing the glass) and three dark diagonal 6 px lines (driftwood) under it.
pub fn daylight() -> Backdrop {
    const SAND: [f32; 3] = [226.0, 212.0, 182.0];
    const WOOD: [u8; 3] = [92, 70, 52];
    const HORIZON: [u8; 3] = [188, 197, 208];
    let (w, h) = (PATTERN_W as usize, PATTERN_H as usize);
    let horizon = h / 2;
    let mut px = vec![255u8; w * h * 4];
    let mut rng = Rng(0xda71);
    for y in 0..h {
        let sky = lerp3(
            [110.0, 165.0, 225.0],
            [230.0, 238.0, 245.0],
            y as f32 / (horizon - 1) as f32,
        );
        for x in 0..w {
            let col = if y < horizon - 1 {
                to_u8(sky)
            } else if y < horizon + 1 {
                HORIZON
            } else {
                let noise = rng.next(17) as f32 - 8.0;
                to_u8(SAND.map(|v| v + noise))
            };
            let i = (y * w + x) * 4;
            px[i..i + 3].copy_from_slice(&col);
        }
    }
    for y in horizon + 1..700 {
        for x in 780..1160 {
            let near = DRIFTWOOD
                .iter()
                .any(|(a, b)| segment_distance(x as f32, y as f32, *a, *b) <= 3.0);
            if near {
                let i = (y * w + x) * 4;
                px[i..i + 3].copy_from_slice(&WOOD);
            }
        }
    }
    Backdrop {
        name: "daylight",
        rgba: px,
        w: PATTERN_W,
        h: PATTERN_H,
    }
}

/// Loads an image; crops the centre to 1920x1080 if it is bigger, keeps it as is otherwise.
pub fn from_file(path: &str) -> Result<Backdrop, String> {
    let img = image::open(path)
        .map_err(|e| format!("{path}: {e}"))?
        .to_rgba8();
    let (iw, ih) = img.dimensions();
    let (w, h) = (iw.min(PATTERN_W), ih.min(PATTERN_H));
    let (x0, y0) = ((iw - w) / 2, (ih - h) / 2);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let start = (((y0 + y) * iw + x0) * 4) as usize;
        rgba.extend_from_slice(&img.as_raw()[start..start + (w * 4) as usize]);
    }
    for px in rgba.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
    Ok(Backdrop {
        name: "wallpaper",
        rgba,
        w,
        h,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(b: &Backdrop, x: u32, y: u32) -> [u8; 3] {
        let i = ((y * b.w + x) * 4) as usize;
        [b.rgba[i], b.rgba[i + 1], b.rgba[i + 2]]
    }

    fn luma(c: [u8; 3]) -> f32 {
        0.2126 * f32::from(c[0]) + 0.7152 * f32::from(c[1]) + 0.0722 * f32::from(c[2])
    }

    #[test]
    fn flat_cards_have_the_documented_luma() {
        let (dark, light) = (flat_dark(), flat_light());
        assert_eq!(px(&dark, 5, 5), [28, 30, 36]);
        assert!((luma(px(&dark, 5, 5)) - 31.0).abs() < 1.5);
        assert_eq!(px(&light, 900, 900), [228, 230, 232]);
        assert!((luma(px(&light, 5, 5)) - 230.0).abs() < 1.5);
        assert_eq!(
            (dark.w, dark.h, dark.rgba.len()),
            (1920, 1080, 1920 * 1080 * 4)
        );
    }

    #[test]
    fn night_is_a_dark_gradient_with_stars_and_streaks() {
        let b = night();
        assert_eq!((b.w, b.h, b.rgba.len()), (1920, 1080, 1920 * 1080 * 4));
        // Corner far from the blob, the streaks and (almost surely) every star: the gradient ends.
        assert_eq!(px(&b, 0, 0), [10, 12, 24]);
        let bottom = px(&b, 0, 1079);
        assert!(bottom[0] >= 40 && bottom[0] < 48, "{bottom:?}");
        // The blob adds violet: brighter than the plain gradient at its centre.
        let at_blob = px(&b, 1240, 360);
        assert!(at_blob[0] > 40 && at_blob[2] > 70, "{at_blob:?}");
        // The streaks cross the glass position (960, 540): lit centre, dark 6 px away.
        assert!(luma(px(&b, 960, 540)) > luma(px(&b, 960, 548)) + 40.0);
        // Stars: pixels of value 180 or more are rare but present.
        let stars = b
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] >= 180 && p[0] == p[1] && p[1] == p[2])
            .count();
        assert!((400..=2400).contains(&stars), "{stars}");
    }

    #[test]
    fn backdrops_are_deterministic() {
        assert!(night().rgba == night().rgba);
        assert!(daylight().rgba == daylight().rgba);
    }

    #[test]
    fn daylight_has_sky_horizon_sand_and_driftwood() {
        let b = daylight();
        assert_eq!(px(&b, 100, 0), [110, 165, 225]);
        let sky = px(&b, 100, 530);
        assert!(sky[0] > 220 && sky[2] > 240, "{sky:?}");
        // Horizon line at y = h / 2.
        assert_eq!(px(&b, 100, 540), [188, 197, 208]);
        // Sand: within +-8 of the base colour, away from the driftwood.
        for x in (0..700).step_by(7) {
            let c = px(&b, x, 900);
            for (v, base) in c.into_iter().zip([226i32, 212, 182]) {
                assert!((i32::from(v) - base).abs() <= 8, "{x}: {c:?}");
            }
        }
        // Driftwood lies under the glass: a dark pixel on its first piece.
        let (x, y) = (910, 600);
        assert_eq!(px(&b, x, y), [92, 70, 52]);
    }
}
