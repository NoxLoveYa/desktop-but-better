use super::layout::trim_cut;
use super::*;

const SAMPLE: &str = "A fairly long window title that cannot fit";

fn alpha_of(img: &TextImage) -> Vec<u8> {
    img.rgba.chunks(4).map(|p| p[3]).collect()
}

/// The index range of the columns that have ink.
fn ink_columns(img: &TextImage) -> Option<(u32, u32)> {
    let [w, h] = img.size;
    let alpha = alpha_of(img);
    let has = |x: u32| (0..h).any(|y| alpha[(y * w + x) as usize] > 0);
    let first = (0..w).find(|&x| has(x))?;
    let last = (0..w).rev().find(|&x| has(x))?;
    Some((first, last))
}

#[test]
fn text_becomes_white_with_coverage_alpha() {
    let img = rasterize("Layers demo", 16).expect("GDI can draw text");
    let [w, h] = img.size;
    assert_eq!(img.rgba.len(), (w * h * 4) as usize);
    assert!(w > 40 && h >= 16, "{w}x{h}");
    let alpha = alpha_of(&img);
    assert!(alpha.iter().any(|&a| a > 200), "no solid glyph pixel");
    assert!(
        alpha.iter().any(|&a| a > 0 && a < 255),
        "no antialiased edge"
    );
    assert!(img.rgba.chunks(4).all(|p| p[..3] == [255, 255, 255]));
    // The padding is empty.
    assert_eq!(alpha[0], 0);
    assert!(!img.truncated && img.shadow.is_none());
}

/// Every line the next test draws: three weights, a limit, a shadow.
fn kept_font_cases() -> Vec<(&'static str, TextStyle)> {
    vec![
        ("dbb", TextStyle::new(12, Weight::Bold)),
        ("Discord", TextStyle::semibold(13)),
        ("IamSwan - Discord", TextStyle::regular(11)),
        (SAMPLE, TextStyle::regular(13).with_max_width(120)),
        (
            "Terminal",
            TextStyle::semibold(14).with_shadow(Shadow {
                offset: [0, 1],
                blur: 3,
            }),
        ),
    ]
}

/// The pixels, size and shadow pixels of one line.
type Drawn = (Vec<u8>, [u32; 2], Option<Vec<u8>>);

fn draw_all() -> Vec<Drawn> {
    kept_font_cases()
        .into_iter()
        .map(|(text, style)| {
            let img = rasterize(text, style).unwrap();
            (img.rgba, img.size, img.shadow.map(|s| s.rgba))
        })
        .collect()
}

/// A font and its DC are kept between calls: a line drawn from the kept ones, after other sizes made the cache evict
/// and make them again, is the same pixel for pixel.
#[test]
fn a_kept_font_draws_what_a_new_one_draws() {
    let first = draw_all();
    assert_eq!(draw_all(), first, "the same fonts again, kept");
    // More sizes than the cache keeps: every font above is deleted and made again.
    for px in 20..40 {
        measure("0123456789", TextStyle::regular(px)).unwrap();
        rasterize("0123456789", TextStyle::semibold(px)).unwrap();
    }
    assert_eq!(draw_all(), first, "the fonts made again");
    let (fonts, _) = gdi::lock().sizes();
    assert!(fonts <= 8, "{fonts} fonts kept");
}

/// What `measure` remembers is what it finds, per font and per limit, and the memo does not grow without bound.
#[test]
fn a_remembered_measure_is_the_measure() {
    let style = TextStyle::regular(13);
    let natural = measure(SAMPLE, style).unwrap();
    assert_eq!(measure(SAMPLE, style).unwrap(), natural);
    let cut = measure(SAMPLE, style.with_max_width(90)).unwrap();
    assert!(cut.truncated && cut.size[0] < natural.size[0]);
    assert_eq!(measure(SAMPLE, style.with_max_width(90)).unwrap(), cut);
    assert_ne!(measure(SAMPLE, TextStyle::regular(16)).unwrap(), natural);
    assert_ne!(
        measure("short", style).unwrap(),
        natural,
        "another line, another size"
    );
    // A shadow does not change the size of the text image.
    let shadowed = style.with_shadow(Shadow {
        offset: [1, 1],
        blur: 2,
    });
    assert_eq!(measure(SAMPLE, shadowed).unwrap(), natural);
    // Errors are not remembered as sizes.
    assert_eq!(measure("", style).err(), Some(TextError::Empty));
    assert_eq!(measure("", style).err(), Some(TextError::Empty));

    for i in 0..700 {
        let line = format!("line {i}");
        assert_eq!(
            measure(&line, style).unwrap(),
            measure(&line, style).unwrap()
        );
    }
    let (_, measures) = gdi::lock().sizes();
    assert!(measures <= 512, "{measures} measures kept");
    assert_eq!(
        measure(SAMPLE, style).unwrap(),
        natural,
        "after the memo was emptied"
    );
}

#[test]
fn bigger_text_is_bigger_and_nothing_gives_nothing() {
    let small = rasterize("Layers demo", 12).unwrap();
    let big = rasterize("Layers demo", 24).unwrap();
    assert!(big.size[0] > small.size[0] && big.size[1] > small.size[1]);
    assert_eq!(rasterize("", 16).err(), Some(TextError::Empty));
    assert_eq!(rasterize("x", 0).err(), Some(TextError::Empty));
    assert_eq!(measure("", 16).err(), Some(TextError::Empty));
}

fn ink(style: TextStyle) -> (TextImage, f32) {
    let img = rasterize("Window title", style).unwrap();
    let sum = alpha_of(&img).iter().map(|&a| f32::from(a)).sum();
    (img, sum)
}

#[test]
fn the_bundled_face_loads_and_the_weights_get_heavier() {
    let (regular, r) = ink(TextStyle::regular(14));
    let (semibold, s) = ink(TextStyle::semibold(14));
    let (bold, b) = ink(TextStyle::new(14, Weight::Bold));
    assert_eq!(
        regular.face,
        Face::JetBrainsMono,
        "the font files must load (else Segoe UI would draw)"
    );
    assert_eq!([semibold.face, bold.face], [Face::JetBrainsMono; 2]);
    // Monospaced: every weight has the same advance, and heavier weights put more ink on it.
    assert_eq!([semibold.size, bold.size], [regular.size; 2]);
    assert!(r < s && s < b, "{r} {s} {b}");
}

#[test]
fn a_monospaced_line_is_as_wide_as_its_characters() {
    for px in [10u32, 12, 13, 16] {
        let one = measure("0", TextStyle::regular(px)).unwrap().size[0] as i32 - 2 * PAD;
        let ten = measure("0123456789", TextStyle::regular(px)).unwrap().size[0] as i32 - 2 * PAD;
        assert!(one >= 5, "{px}px: {one}");
        assert_eq!(ten, 10 * one, "{px}px");
        // A space and an "i" take the same room as a "0".
        let spaced = measure("0 i0 i0 i0 i0 i", TextStyle::regular(px))
            .unwrap()
            .size[0] as i32
            - 2 * PAD;
        assert_eq!(spaced, 15 * one, "{px}px");
    }
}

/// Many threads measure at once right after process start (the bundled font not loaded yet): every width is the
/// monospaced one, never a stray face's or a half-registered font's.
#[test]
fn concurrent_measuring_gives_sane_widths() {
    let threads: Vec<_> = (0..16)
        .map(|_| {
            std::thread::spawn(|| {
                for _ in 0..200 {
                    for px in [10u32, 12, 13, 16] {
                        let one =
                            measure("0", TextStyle::regular(px)).unwrap().size[0] as i32 - 2 * PAD;
                        let ten = measure("0123456789", TextStyle::regular(px)).unwrap().size[0]
                            as i32
                            - 2 * PAD;
                        assert!((5..=20).contains(&one), "{px}px: one {one}");
                        assert_eq!(ten, 10 * one, "{px}px");
                    }
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
}

#[test]
fn small_text_has_solid_stems_and_no_blur_halo() {
    // A vertical stem ("l", "I") at 12 px is drawn with at least one fully covered pixel per row it spans, and the
    // coverage next to it is not a wide grey smear: most of the ink is either solid or empty.
    let img = rasterize("llIIllII", TextStyle::regular(12)).unwrap();
    let alpha = alpha_of(&img);
    let solid = alpha.iter().filter(|&&a| a >= 200).count();
    let faint = alpha.iter().filter(|&&a| (1..64).contains(&a)).count();
    assert!(solid > 0 && faint <= solid, "solid {solid}, faint {faint}");
}

#[test]
fn ellipsis_fits_the_width() {
    let natural = measure(SAMPLE, TextStyle::regular(13)).unwrap();
    assert!(!natural.truncated);
    for max in [natural.size[0] - 1, 200, 120, 60, 30] {
        let style = TextStyle::regular(13).with_max_width(max);
        let img = rasterize(SAMPLE, style).unwrap();
        assert!(img.truncated, "max {max}");
        assert!(img.size[0] <= max, "max {max}: image is {}", img.size[0]);
        assert_eq!(measure(SAMPLE, style).unwrap().size, img.size);
        let (_, last) = ink_columns(&img).expect("an ellipsis has ink");
        assert!(last < img.size[0]);
    }
    // A line that fits is untouched and keeps its natural size.
    let roomy = TextStyle::regular(13).with_max_width(natural.size[0]);
    let img = rasterize(SAMPLE, roomy).unwrap();
    assert!(!img.truncated);
    assert_eq!(img.size, natural.size);
}

#[test]
fn the_cut_line_is_narrower_the_smaller_the_limit() {
    let wide = measure(SAMPLE, TextStyle::regular(13).with_max_width(180)).unwrap();
    let narrow = measure(SAMPLE, TextStyle::regular(13).with_max_width(90)).unwrap();
    assert!(narrow.size[0] < wide.size[0]);
}

#[test]
fn a_limit_narrower_than_an_ellipsis_draws_nothing() {
    let style = TextStyle::regular(13).with_max_width(4);
    assert_eq!(rasterize(SAMPLE, style).err(), Some(TextError::Empty));
}

#[test]
fn a_surrogate_pair_is_not_split() {
    let wide: Vec<u16> = "ab\u{1F600}cd".encode_utf16().collect();
    // Cutting after the high surrogate would split the pair.
    assert_eq!(trim_cut(&wide, 3), 2);
    assert_eq!(trim_cut(&wide, 4), 4);
    let spaced: Vec<u16> = "ab  cd".encode_utf16().collect();
    assert_eq!(trim_cut(&spaced, 4), 2);
}

#[test]
fn the_shadow_pads_the_image_and_is_blurred() {
    let style = TextStyle::semibold(14).with_shadow(Shadow {
        offset: [0, 1],
        blur: 4,
    });
    let img = rasterize("Terminal", style).unwrap();
    let shadow = img.shadow.as_ref().expect("a shadow was asked for");
    let [w, h] = img.size;
    assert!(
        shadow.size[0] > w && shadow.size[1] > h,
        "{:?}",
        shadow.size
    );
    assert_eq!(
        shadow.rgba.len(),
        (shadow.size[0] * shadow.size[1] * 4) as usize
    );
    // The text image lies inside the shadow image.
    assert!(shadow.origin[0] < 0 && shadow.origin[1] < 0);
    assert!(shadow.origin[0] + shadow.size[0] as i32 > w as i32);
    assert!(shadow.origin[1] + shadow.size[1] as i32 > h as i32);
    // Blurred: soft values, no value above the text's, and an empty outer ring.
    let s_alpha: Vec<u8> = shadow.rgba.chunks(4).map(|p| p[3]).collect();
    let soft = s_alpha.iter().filter(|&&a| a > 0 && a < 255).count();
    let solid = alpha_of(&img).iter().filter(|&&a| a == 255).count();
    assert!(soft > 0);
    assert!(s_alpha.iter().filter(|&&a| a == 255).count() < solid);
    assert!(shadow.rgba.chunks(4).all(|p| p[..3] == [255, 255, 255]));
    assert_eq!(s_alpha[0], 0);
    assert_eq!(*s_alpha.last().unwrap(), 0);
    // The blur keeps the energy: the summed coverage stays within a few percent.
    let before: f32 = alpha_of(&img).iter().map(|&a| f32::from(a)).sum();
    let after: f32 = s_alpha.iter().map(|&a| f32::from(a)).sum();
    assert!((after / before - 1.0).abs() < 0.05, "{before} -> {after}");
}

#[test]
fn a_shadow_without_blur_is_the_shifted_text() {
    let style = TextStyle::semibold(14).with_shadow(Shadow {
        offset: [2, 3],
        blur: 0,
    });
    let img = rasterize("Dock", style).unwrap();
    let shadow = img.shadow.unwrap();
    assert_eq!(shadow.size, img.size);
    assert_eq!(shadow.origin, [2, 3]);
    assert_eq!(shadow.rgba, img.rgba);
}
