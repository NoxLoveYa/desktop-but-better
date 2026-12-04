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
