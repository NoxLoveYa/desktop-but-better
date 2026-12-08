//! What one presented frame of the magnifying dock costs the GPU engine, in a real window on the secondary monitor
//! (docs/gpu-pass.md section 8). The timestamp queries only see the passes; this reads the process's own
//! `\GPU Engine(*)\Utilization Percentage` beside it (`tools\gpu-frame\measure.ps1` starts it and samples).
//!
//! Run on purpose: `cargo test -p dbb-shell --bin dbb-shell frame_cost -- --ignored --nocapture`. The window is
//! `WS_EX_NOACTIVATE`, shown with `SW_SHOWNOACTIVATE`; nothing takes the foreground, moves the cursor or sends input.
//! It presents `DBB_FRAME_RATE` frames a second (default 280) for `DBB_FRAME_SECS` seconds (default 14), the real dock
//! scene (`Items::sync`, `Scene`, the owner's look) with the icons magnifying around a cursor that sweeps the dock.
//! `DBB_FRAME_FLOOR=1` presents a bare cleared frame instead: what a present costs whatever it draws.

use super::bench::{at, grow_of, owner_look, P};
use super::*;
use crate::glass_window::native::{default_proc, Pair, Spec};
use dbb_win::{
    backdrop::{BackdropFrame, Rect as WinRect, Region},
    comp::OverlayTarget,
    monitor::secondary_monitor,
};
use std::time::{Duration, Instant};
use windows::{
    core::w,
    Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    },
};

/// The dock window when magnified (the owner's trace: canvas 598x249).
const WINDOW: [u32; 2] = [598, 249];
const ICONS: usize = 9;
const BASE: f32 = 44.0;
const EXTRA: f32 = 36.0;
const GAP: f32 = 8.0;
const ICON_PX: u32 = 80;
const Z_ICON: i32 = 100;
const SLOT_INDICATOR: usize = 100;

fn env_or(name: &str, default: f64) -> f64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// Icon `i`'s rectangle and the glass's, for a cursor at `cursor` (window x): the icons near it grow, the strip follows.
fn layout(cursor: f32) -> (Vec<RectF>, RectF) {
    let rest = ICONS as f32 * BASE + GAP * (ICONS as f32 - 1.0);
    let first = (WINDOW[0] as f32 - rest) / 2.0 + BASE / 2.0;
    let mut sizes = [BASE; ICONS];
    for (i, s) in sizes.iter_mut().enumerate() {
        let d = (first + i as f32 * (BASE + GAP) - cursor) / 70.0;
        *s = BASE + EXTRA * (-d * d).exp();
    }
    let total: f32 = sizes.iter().sum::<f32>() + GAP * (ICONS as f32 - 1.0);
    let mut x = (WINDOW[0] as f32 - total) / 2.0;
    let bottom = WINDOW[1] as f32 - 8.0;
    let tallest = sizes.iter().cloned().fold(0.0, f32::max);
    let glass_h = BASE + 32.0 + (tallest - BASE) * 0.5;
    let icons = sizes
        .iter()
        .map(|&s| {
            let r = at(x, bottom - 14.0 - s, s, s);
            x += s + GAP;
            r
        })
        .collect();
    let glass = at(
        (WINDOW[0] as f32 - total) / 2.0 - 14.0,
        bottom - glass_h,
        total + 28.0,
        glass_h,
    );
    (icons, glass)
}

fn icon_image(i: usize) -> Vec<u8> {
    let mut px = Vec::with_capacity((ICON_PX * ICON_PX * 4) as usize);
    for y in 0..ICON_PX {
        for x in 0..ICON_PX {
            let v = ((x * 3 + y * 2) as usize + i * 17) as u8;
            // Premultiplied: colour never above alpha.
            px.extend_from_slice(&[v / 2, v / 3, v / 4, 200]);
        }
    }
    px
}

/// The dock's content for `cursor`: glass, the icons as textured quads, an indicator under every other one.
fn set_scene(content: &mut Content, cursor: f32) {
    let (icons, glass) = layout(cursor);
    content.set_piece(0, glass, 20.0);
    for (i, r) in icons.iter().enumerate() {
        content.set_quad(
            i,
            QuadSpec {
                z: Z_ICON,
                rect: *r,
                radius: 0.0,
                fill: Fill::Solid([1.0; 4]),
                image: Some(i),
                opacity: 1.0,
            },
        );
        if i % 2 == 0 {
            let w = 6.0;
            content.set_quad(
                SLOT_INDICATOR + i,
                QuadSpec {
                    z: Z_ICON - 10,
                    rect: at(r.x + r.w / 2.0 - w / 2.0, glass.y + glass.h - 9.0, w, 3.0),
                    radius: 1.5,
                    fill: Fill::Solid([0.1, 0.1, 0.1, 0.9]),
                    image: None,
                    opacity: 1.0,
                },
            );
        }
    }
}

fn pump() {
    let mut msg = MSG::default();
    // SAFETY: plain calls on this thread's queue; the message is the one just taken.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// What every present costs whatever it draws: one cleared swap chain buffer, one submit, one present (the scene is
/// not drawn). `DBB_FRAME_FLOOR=1` runs this in place of the dock frame.
fn floor_frame(render: &Render) {
    let gpu = &render.shared.device.gpu;
    let wgpu::CurrentSurfaceTexture::Success(frame) = render.surface.surface.get_current_texture()
    else {
        return;
    };
    let view = frame
        .texture
        .create_view(&wgpu::TextureViewDescriptor::default());
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("floor"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(clear()),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    }));
    gpu.queue.submit([encoder.finish()]);
    gpu.queue.present(frame);
}

#[test]
#[ignore = "a measurement on the secondary monitor: run it on purpose, with --nocapture"]
fn frame_cost_of_the_magnifying_dock() {
    let Some(monitor) = secondary_monitor() else {
        eprintln!("no secondary monitor: skipped");
        return;
    };
    let secs = env_or("DBB_FRAME_SECS", 14.0);
    let period = Duration::from_secs_f64(1.0 / env_or("DBB_FRAME_RATE", 280.0));
    let left = monitor.x + (monitor.w as i32 - WINDOW[0] as i32) / 2;
    let top = monitor.y + monitor.h as i32 - WINDOW[1] as i32 - 40;
    let spec = Spec {
        class: w!("DbbFrameCost"),
        proc: default_proc,
    };
    let rect = WinRect {
        left,
        top,
        right: left + WINDOW[0] as i32,
        bottom: top + WINDOW[1] as i32,
    };
    let pair = Pair::create(&spec, rect).expect("window");
    let overlay = OverlayTarget::new(pair.visible).expect("overlay");
    pair.show();

    let look = owner_look();
    let grow = grow_of(
        &look,
        &[P {
            rect: at(0.0, 0.0, 590.0, 130.0),
            radius: 20.0,
            flat: false,
            bounds: Some(at(4.0, 111.0, 590.0, 130.0)),
        }],
        32,
    );
    let mut render = Render::new(&overlay, WINDOW).expect("render");
    render.enter_refraction(grow);
    let canvas = [WINDOW[0] + 2 * grow, WINDOW[1] + 2 * grow];
    let region = Region {
        x: left - grow as i32,
        y: top - grow as i32,
        w: canvas[0],
        h: canvas[1],
    };
    let bgra: Vec<u8> = (0..canvas[0] * canvas[1])
        .flat_map(|p| [90, (p % 200) as u8, 120, 255])
        .collect();
    assert!(render.upload(BackdropFrame::new(region, bgra, 0, 1)));

    let mut content = Content::default();
    for i in 0..ICONS {
        content
            .set_image(i, &icon_image(i), ICON_PX, ICON_PX, Alpha::Premultiplied)
            .expect("image");
    }
    content.set_piece_bounds(0, Some(at(4.0, 111.0, 590.0, 130.0)));

    println!("FRAME-COST pid={} running", std::process::id());
    let started = Instant::now();
    let mut next = started;
    let floor = std::env::var_os("DBB_FRAME_FLOOR").is_some();
    let (mut drawn, mut other) = (0u64, 0u64);
    while started.elapsed().as_secs_f64() < secs {
        pump();
        let t = started.elapsed().as_secs_f32();
        set_scene(
            &mut content,
            WINDOW[0] as f32 * (0.5 + 0.4 * (t * std::f32::consts::PI).sin()),
        );
        render.sync(&content, &look, 96);
        if floor {
            floor_frame(&render);
            drawn += 1;
        } else {
            match render.present().expect("present") {
                Outcome::Drawn => drawn += 1,
                _ => other += 1,
            }
        }
        next += period;
        while Instant::now() < next {
            std::thread::yield_now();
        }
    }
    let wall = started.elapsed().as_secs_f64();
    println!(
        "FRAME-COST done: canvas {}x{} grow {grow}, {drawn} presented ({:.1}/s), {other} not drawn",
        canvas[0],
        canvas[1],
        drawn as f64 / wall
    );
    drop(render);
    drop(overlay);
    pair.destroy();
    // The shared device sits in a thread local that panics when the test thread tears it down after its window.
    std::process::exit(0);
}
