//! Offscreen check of `dbb_win::text`: renders the top bar's three text styles (Bold monogram, Semibold app name,
//! Regular title and clock) at the sizes the shell uses, light on dark, and writes a PNG (default
//! `target/text-sheet.png`), magnified 4x with nearest sampling so single pixels are visible. Each row is one size.
//! Run: `cargo run -p dbb-win --example text_sheet [out.png]`. No window.

use dbb_win::text::{self, TextImage, TextStyle, Weight};

const ZOOM: usize = 4;
const GAP: usize = 8;
const ROW_GAP: usize = 3;

fn main() {
    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "target/text-sheet.png".into());
    let bg = [18u8, 18, 22];
    let fg = [247u8, 247, 250];
    // Light text at the title's 70 % opacity, as the bar draws it.
    let title_opacity = 0.70;

    let parts = |px: u32| -> Vec<(TextImage, f32)> {
        let make = |s: &str, w: Weight| text::rasterize(s, TextStyle::new(px, w)).expect("text");
        vec![
            (make("dbb", Weight::Bold), 1.0),
            (make("Discord", Weight::Semibold), 1.0),
            (make("IamSwan - Discord", Weight::Regular), title_opacity),
            (make("Fri 4 Dec 21:42", Weight::Regular), 1.0),
        ]
    };
    let rows: Vec<Vec<(TextImage, f32)>> = [10u32, 11, 12, 13, 14].into_iter().map(parts).collect();
    let face = rows[0][0].0.face;
    let row_h: Vec<usize> = rows
        .iter()
        .map(|r| r.iter().map(|p| p.0.size[1] as usize).max().unwrap())
        .collect();
    let width = rows
        .iter()
        .map(|r| r.iter().map(|p| p.0.size[0] as usize + GAP).sum::<usize>())
        .max()
        .unwrap();
    let height: usize = row_h.iter().map(|h| h + ROW_GAP).sum();
    let mut canvas = vec![0u8; width * height * 3];
    canvas
        .as_chunks_mut::<3>()
        .0
        .iter_mut()
        .for_each(|px| *px = bg);
    let mut y0 = 0;
    for (row, h) in rows.iter().zip(&row_h) {
        let mut x0 = 0;
        for (img, opacity) in row {
            let [w, ih] = img.size.map(|v| v as usize);
            let top = y0 + (h - ih) / 2;
            for y in 0..ih {
                for x in 0..w {
                    let a = f32::from(img.rgba[(y * w + x) * 4 + 3]) / 255.0 * opacity;
                    let o = ((top + y) * width + x0 + x) * 3;
                    for c in 0..3 {
                        canvas[o + c] =
                            (f32::from(bg[c]) * (1.0 - a) + f32::from(fg[c]) * a).round() as u8;
                    }
                }
            }
            x0 += w + GAP;
        }
        y0 += h + ROW_GAP;
    }
    let mut big = vec![0u8; width * ZOOM * height * ZOOM * 3];
    for y in 0..height * ZOOM {
        for x in 0..width * ZOOM {
            let s = ((y / ZOOM) * width + x / ZOOM) * 3;
            let d = (y * width * ZOOM + x) * 3;
            big[d..d + 3].copy_from_slice(&canvas[s..s + 3]);
        }
    }
    image::save_buffer(
        &out,
        &big,
        (width * ZOOM) as u32,
        (height * ZOOM) as u32,
        image::ColorType::Rgb8,
    )
    .expect("write png");
    println!("wrote {out} (face {face:?}, row heights {row_h:?})");
}
