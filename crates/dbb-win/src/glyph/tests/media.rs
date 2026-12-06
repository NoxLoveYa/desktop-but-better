use super::*;
use std::fs;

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
