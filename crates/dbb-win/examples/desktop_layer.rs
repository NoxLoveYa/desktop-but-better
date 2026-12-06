//! Desktop-layer capture check (`dbb_win::desktop_layer`): prints the layer found in the shell's window tree and
//! writes the middle crop of the primary monitor as the settings preview takes it to a PNG (default
//! `target/desktop-layer.png`). No visible window, no focus, no input: the capture uses a hidden window off every
//! monitor. Run: `cargo run -p dbb-win --example desktop_layer [out.png] [width_frac]`.

use dbb_win::{desktop_layer, monitor, wallpaper};

fn main() {
    dbb_win::dpi::make_dpi_aware();
    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "target/desktop-layer.png".into());
    let frac: f32 = std::env::args()
        .nth(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0.6);
    let Some(m) = monitor::monitor_at(0, 0) else {
        return println!("no primary monitor");
    };
    let rect = dbb_win::backdrop::Rect {
        left: m.x,
        top: m.y,
        right: m.x + m.w as i32,
        bottom: m.y + m.h as i32,
    };
    println!("primary monitor {}x{} at ({}, {})", m.w, m.h, m.x, m.y);
    for n in desktop_layer::os::snapshot() {
        println!(
            "  {:>10x} parent {:>10x} {:<28} pid {:>6} visible {}",
            n.hwnd, n.parent, n.class, n.pid, n.visible
        );
    }
    println!("layer: {:?}", desktop_layer::os::detect_now());
    let t = std::time::Instant::now();
    match desktop_layer::capture_crop(rect, [1280, 148], frac) {
        Ok(c) => {
            println!(
                "captured {}x{} from {:#x} in {:?} (mean luma {:.3})",
                c.size[0],
                c.size[1],
                c.source,
                t.elapsed(),
                desktop_layer::mean_luma(&c.rgba)
            );
            image::save_buffer(&out, &c.rgba, c.size[0], c.size[1], image::ColorType::Rgba8)
                .expect("write png");
            println!("skipped before it: {:?}", c.tried);
            println!("wrote {out}");
        }
        Err(e) => println!("capture failed: {e}"),
    }
    let t = std::time::Instant::now();
    let file = wallpaper::sample(rect, 28);
    println!("file sample: {file:?}");
    println!(
        "layer_luma (strip 28): {:?} in {:?}",
        desktop_layer::layer_luma(rect, 28, None),
        t.elapsed()
    );
}
