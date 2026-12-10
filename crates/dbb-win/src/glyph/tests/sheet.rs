use std::fs;

use super::*;
use crate::text::{self, Shadow, TextStyle};

/// The glyphs at 48, 24 and 16 px; returns the `y` below them.
fn glyph_rows(sheet: &mut Canvas) -> usize {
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
    y
}

/// The battery item as the bar draws it; returns the `y` below it.
fn battery_row(sheet: &mut Canvas, w: usize, mut y: usize) -> usize {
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
    y
}

/// The audio glyphs on the bar's colour at 20 and 16 px, as the Sound popover and the microphone item draw them;
/// returns the `y` below them.
fn audio_rows(sheet: &mut Canvas, w: usize, mut y: usize) -> usize {
    const AUDIO: [Glyph; 13] = [
        Glyph::Mic,
        Glyph::MicMuted,
        Glyph::Headphones,
        Glyph::Headset,
        Glyph::SpeakerDevice,
        Glyph::Monitor,
        Glyph::Digital,
        Glyph::Virtual,
        Glyph::Remote,
        Glyph::Eye,
        Glyph::EyeSlash,
        Glyph::Ignore,
        Glyph::Restore,
    ];
    for px in [20u32, 16] {
        y += 6;
        sheet.fill(0, y, w, 30, [62, 72, 92]);
        for (i, glyph) in AUDIO.into_iter().enumerate() {
            let icon = rasterize(glyph, px).unwrap();
            let at = [12 + i as i32 * 48, y as i32 + (30 - px as i32) / 2];
            sheet.blend(&icon.rgba, icon.size, at, [255, 255, 255], 1.0);
        }
        y += 30;
    }
    y
}

/// The status glyphs side by side at 20 px, as the bar lines them up: display, volume, network, battery.
fn status_row(sheet: &mut Canvas, w: usize, mut y: usize) -> usize {
    y += 6;
    sheet.fill(0, y, w, 30, [62, 72, 92]);
    let glyphs = [
        Glyph::Brightness,
        Glyph::Speaker3,
        Glyph::Wifi3,
        Glyph::Battery5,
    ];
    for (i, glyph) in glyphs.into_iter().enumerate() {
        let icon = rasterize(glyph, 20).unwrap();
        let x = 12 + i as i32 * 34;
        sheet.blend(
            &icon.rgba,
            icon.size,
            [x, y as i32 + 5],
            [255, 255, 255],
            1.0,
        );
    }
    y + 30
}

/// The top bar's text and island glyphs; returns the `y` below them.
fn top_bar_row(sheet: &mut Canvas, w: usize, mut y: usize) -> usize {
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
    y
}

/// The dock labels, with and without a shadow.
fn dock_row(sheet: &mut Canvas, w: usize, mut y: usize) {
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
}

/// Writes `target/glyph-sheet.png`: every glyph at 48, 24 and 16 px, then text in the styles
/// of the top bar (semibold name, regular title at 70 %, cut with an ellipsis) and of a dock
/// label (white with a shadow).
#[test]
fn writes_the_glyph_sheet() {
    // 720 px held the audio rows; the status row adds 36 px, the peripherals row 42 px and the stats rows 84 px below
    // them, and the four stats glyphs a ninth row of glyphs (60 px).
    let (w, h) = (780usize, 942usize);
    let mut sheet = Canvas::new(w, h, BG);
    let y = glyph_rows(&mut sheet);
    let y = battery_row(&mut sheet, w, y);
    let y = audio_rows(&mut sheet, w, y);
    let y = status_row(&mut sheet, w, y);
    let y = super::peripherals::sheet_row(&mut sheet, w, y);
    let y = super::stats::sheet_rows(&mut sheet, w, y);
    let y = top_bar_row(&mut sheet, w, y);
    dock_row(&mut sheet, w, y);

    let path = sheet_path();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, png_rgb(w, h, &sheet.rgb)).unwrap();
    assert!(path.exists());
}
