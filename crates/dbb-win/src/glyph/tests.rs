use std::{fs, path::PathBuf};

use super::*;
use crate::text::{self, Shadow, TextStyle};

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

/// Writes `target/glyph-sheet.png`: every glyph at 48, 24 and 16 px, then text in the styles
/// of the top bar (semibold name, regular title at 70 %, cut with an ellipsis) and of a dock
/// label (white with a shadow).
#[test]
fn writes_the_glyph_sheet() {
    let (w, h) = (780usize, 580usize);
    let mut sheet = Canvas::new(w, h, BG);
    let ink = [235, 238, 245];

    let mut y = 12usize;
    for chunk in Glyph::ALL.chunks(12) {
        for (i, &glyph) in chunk.iter().enumerate() {
            let img = rasterize(glyph, 48).unwrap();
            sheet.blend(
                &img.rgba,
                img.size,
                [(12 + i * 62) as i32, y as i32],
                ink,
                1.0,
            );
        }
        y += 60;
    }
    for px in [24u32, 16] {
        for (i, &glyph) in Glyph::ALL.iter().enumerate() {
            let img = rasterize(glyph, px).unwrap();
            let x = 12 + i * (px as usize + 8);
            sheet.blend(&img.rgba, img.size, [x as i32, y as i32], ink, 1.0);
        }
        y += px as usize + 14;
    }

    // The battery item as the bar draws it: every battery glyph at 20 px beside its percentage, on the bar's colour.
    y += 6;
    sheet.fill(0, y, w, 30, [62, 72, 92]);
    let battery = Glyph::ALL
        .iter()
        .copied()
        .filter(|g| format!("{g:?}").starts_with("Battery"));
    for (i, glyph) in battery.enumerate() {
        let x = 12 + i as i32 * 62;
        let icon = rasterize(glyph, 20).unwrap();
        sheet.blend(
            &icon.rgba,
            icon.size,
            [x, y as i32 + 5],
            [255, 255, 255],
            1.0,
        );
        let pct = text::rasterize("83%", TextStyle::regular(13)).unwrap();
        sheet.blend(
            &pct.rgba,
            pct.size,
            [x + 22, y as i32 + 5],
            [255, 255, 255],
            1.0,
        );
    }
    y += 30;

    // Top bar: app name (semibold), window title (regular, 70 %, cut at 190 px).
    y += 6;
    sheet.fill(0, y, w, 30, [62, 72, 92]);
    let name = text::rasterize("Terminal", TextStyle::semibold(14)).unwrap();
    sheet.blend(
        &name.rgba,
        name.size,
        [12, y as i32 + 5],
        [255, 255, 255],
        1.0,
    );
    let long_title = "dbb-win — a very long window title that must be cut";
    let title_style = TextStyle::regular(14).with_max_width(190);
    let title = text::rasterize(long_title, title_style).unwrap();
    assert!(title.truncated && title.size[0] <= 190);
    sheet.blend(
        &title.rgba,
        title.size,
        [12 + name.size[0] as i32 + 6, y as i32 + 5],
        [255, 255, 255],
        0.7,
    );
    let measured = text::measure(long_title, title_style).unwrap();
    assert_eq!(measured.size, title.size);

    // A bell and a chevron beside the text, as the centre island would have them.
    let bell = rasterize(Glyph::Bell, 20).unwrap();
    sheet.blend(
        &bell.rgba,
        bell.size,
        [420, y as i32 + 5],
        [255, 255, 255],
        1.0,
    );
    let chevron = rasterize(Glyph::ChevronDown, 16).unwrap();
    sheet.blend(
        &chevron.rgba,
        chevron.size,
        [450, y as i32 + 7],
        [255, 255, 255],
        0.8,
    );

    // Dock labels on a bright wallpaper: white text, soft shadow below, then the same text
    // without the shadow for comparison.
    y += 42;
    sheet.fill(0, y, w, 52, [150, 178, 205]);
    let shadowed = TextStyle::semibold(13).with_shadow(Shadow {
        offset: [0, 1],
        blur: 4,
    });
    for (i, label) in ["Finder", "Terminal", "Settings"].iter().enumerate() {
        let x = 20 + i as i32 * 110;
        let img = text::rasterize(label, shadowed).unwrap();
        let shadow = img.shadow.as_ref().unwrap();
        sheet.blend(
            &shadow.rgba,
            shadow.size,
            [x + shadow.origin[0], y as i32 + 14 + shadow.origin[1]],
            [0, 0, 0],
            0.7,
        );
        sheet.blend(
            &img.rgba,
            img.size,
            [x, y as i32 + 14],
            [255, 255, 255],
            1.0,
        );
    }
    let plain = text::rasterize("Plain", TextStyle::semibold(13)).unwrap();
    sheet.blend(
        &plain.rgba,
        plain.size,
        [20 + 3 * 110, y as i32 + 14],
        [255, 255, 255],
        1.0,
    );

    let path = sheet_path();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, png_rgb(w, h, &sheet.rgb)).unwrap();
    assert!(path.exists());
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

// ---- the media glyphs ----

const MEDIA: [Glyph; 8] = [
    Glyph::MediaPrevious,
    Glyph::MediaPlay,
    Glyph::MediaPause,
    Glyph::MediaNext,
    Glyph::Shuffle,
    Glyph::Repeat,
    Glyph::RepeatOne,
    Glyph::MusicNote,
];

/// Bounding box (min x, min y, max x, max y) of the pixels above `level`, and the centre of mass of the ink, all in
/// grid units (24 per side).
fn ink_box(glyph: Glyph, px: usize, level: u8) -> ([f32; 4], [f32; 2]) {
    let c = coverage(glyph, px as u32);
    let unit = 24.0 / px as f32;
    let (mut bounds, mut sum, mut mass) = (
        [f32::MAX, f32::MAX, f32::MIN, f32::MIN],
        [0.0f32; 2],
        0.0f32,
    );
    for (i, &v) in c.iter().enumerate() {
        let (x, y) = ((i % px) as f32, (i / px) as f32);
        if v > level {
            bounds = [
                bounds[0].min(x * unit),
                bounds[1].min(y * unit),
                bounds[2].max((x + 1.0) * unit),
                bounds[3].max((y + 1.0) * unit),
            ];
        }
        let weight = f32::from(v) / 255.0;
        sum = [
            sum[0] + weight * (x + 0.5) * unit,
            sum[1] + weight * (y + 0.5) * unit,
        ];
        mass += weight;
    }
    (bounds, [sum[0] / mass, sum[1] / mass])
}

#[test]
fn media_glyphs_rasterise_from_11_to_48_px_with_the_ink_inside_the_box() {
    for glyph in MEDIA {
        for px in 11usize..=48 {
            let c = coverage(glyph, px as u32);
            assert!(c.iter().any(|&v| v > 160), "{glyph:?} {px}: nothing solid");
            assert!(
                c.iter().any(|&v| v > 0 && v < 255),
                "{glyph:?} {px}: no antialiased edge"
            );
            let border = (0..px).flat_map(|i| [i, (px - 1) * px + i, i * px, i * px + px - 1]);
            for i in border {
                assert_eq!(c[i], 0, "{glyph:?} {px}: ink on the border at {i}");
            }
        }
        // The design keeps a margin of 1.5 units on every side, as the rest of the set.
        let ([x0, y0, x1, y1], _) = ink_box(glyph, 96, 0);
        assert!(
            x0 >= 1.5 && y0 >= 1.5 && x1 <= 22.5 && y1 <= 22.5,
            "{glyph:?}: {x0} {y0} {x1} {y1}"
        );
    }
}

#[test]
fn the_media_glyphs_fill_the_box_like_the_rest_of_the_set() {
    // Optical size: the transport shapes are 14 units high; every media glyph spans at least 13 units on one axis
    // and no more than 20 on either (the speaker is 14 high, the bell 16, the battery 20 wide).
    for glyph in MEDIA {
        let ([x0, y0, x1, y1], _) = ink_box(glyph, 96, 0);
        let (w, h) = (x1 - x0, y1 - y0);
        assert!(
            w.max(h) >= 13.0 && w <= 20.5 && h <= 20.5,
            "{glyph:?}: {w} x {h}"
        );
    }
}

#[test]
fn play_is_optically_centred_not_box_centred() {
    let ([x0, _, x1, _], centre_of_mass) = ink_box(Glyph::MediaPlay, 96, 128);
    let box_centre = (x0 + x1) / 2.0;
    // The box of the ink sits right of the middle, so the weight of the triangle (its base) is near the middle.
    assert!(box_centre > 12.5, "box centre {box_centre}");
    assert!(
        (centre_of_mass[0] - 12.0).abs() < 1.5,
        "centre of mass {}",
        centre_of_mass[0]
    );
    assert!(centre_of_mass[0] < box_centre);
    assert!((centre_of_mass[1] - 12.0).abs() < 0.3);
}

#[test]
fn previous_is_next_turned_over_and_pause_is_two_equal_bars() {
    let n = 96usize;
    let (next, previous) = (
        coverage(Glyph::MediaNext, n as u32),
        coverage(Glyph::MediaPrevious, n as u32),
    );
    for y in 0..n {
        for x in 0..n {
            let (a, b) = (
                i32::from(next[y * n + x]),
                i32::from(previous[y * n + n - 1 - x]),
            );
            assert!((a - b).abs() <= 2, "({x},{y}): {a} vs {b}");
        }
    }
    let pause = coverage(Glyph::MediaPause, n as u32);
    let half = |left: bool| -> u32 {
        (0..n)
            .flat_map(|y| (0..n / 2).map(move |x| (x, y)))
            .map(|(x, y)| u32::from(pause[y * n + if left { x } else { n - 1 - x }]))
            .sum()
    };
    assert_eq!(half(true), half(false));
    // The gap between the bars is empty.
    assert!((0..n).all(|y| pause[y * n + n / 2] == 0));
}

#[test]
fn repeat_one_adds_ink_to_repeat_and_the_arrows_point_the_right_way() {
    let ink = |g: Glyph| coverage(g, 96).iter().map(|&v| u32::from(v)).sum::<u32>();
    assert!(ink(Glyph::RepeatOne) > ink(Glyph::Repeat));
    // The loop is point symmetric: turned by a half turn, repeat is itself.
    let n = 96usize;
    let c = coverage(Glyph::Repeat, n as u32);
    for i in 0..n * n {
        assert!(
            (i32::from(c[i]) - i32::from(c[n * n - 1 - i])).abs() <= 2,
            "{i}"
        );
    }
    // Shuffle is symmetric top to bottom (one arrow climbs, the other falls) except for the crossing.
    let (_, shuffle) = ink_box(Glyph::Shuffle, 96, 0);
    assert!((shuffle[1] - 12.0).abs() < 0.3, "{shuffle:?}");
}

/// A glyph at `k` times its size, pixels repeated.
fn magnify(img: &GlyphImage, k: usize) -> (Vec<u8>, [u32; 2]) {
    let n = img.size[0] as usize;
    let mut out = Vec::with_capacity(n * n * k * k * 4);
    for y in 0..n * k {
        for x in 0..n * k {
            out.extend_from_slice(&img.rgba[((y / k) * n + x / k) * 4..][..4]);
        }
    }
    (out, [(n * k) as u32, (n * k) as u32])
}

/// Writes `target/glyph-preview/<name>.png` for each media glyph: 14, 18, 24 and 48 px as drawn on the top row, and
/// 14, 18 and 24 px enlarged four times below, light on dark. Run with `-- --ignored writes_the_media_glyph_preview`.
#[test]
#[ignore = "writes pictures for the eye"]
fn writes_the_media_glyph_preview() {
    let dir = sheet_path().with_file_name("glyph-preview");
    fs::create_dir_all(&dir).unwrap();
    let ink = [235, 238, 245];
    for glyph in MEDIA {
        let (w, h) = (480usize, 48 + 24 + 96 + 36);
        let mut sheet = Canvas::new(w, h, BG);
        let mut x = 12i32;
        for px in [14u32, 18, 24, 48] {
            let img = rasterize(glyph, px).unwrap();
            sheet.blend(
                &img.rgba,
                img.size,
                [x, 12 + (48 - px as i32) / 2],
                ink,
                1.0,
            );
            x += px as i32 + 14;
        }
        let mut x = 12i32;
        for px in [14u32, 18, 24] {
            let (rgba, size) = magnify(&rasterize(glyph, px).unwrap(), 4);
            sheet.blend(&rgba, size, [x, 84], ink, 1.0);
            x += size[0] as i32 + 14;
        }
        let name = format!("{glyph:?}").to_lowercase();
        fs::write(dir.join(format!("{name}.png")), png_rgb(w, h, &sheet.rgb)).unwrap();
    }
}
