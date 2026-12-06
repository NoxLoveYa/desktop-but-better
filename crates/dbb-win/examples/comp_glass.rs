//! Desktop check of `dbb_win::comp` (about 3 s, no input, no activation).
//!
//! One click-through, topmost, never-activated window with
//!
//! * two glass sprites made by `GlassTarget::add_sprite`: A (resized by `set_rect`) and B (a
//!   clip-only island whose clip shrinks at 1 s). Their veil is fully opaque (amount 1, slope 0), so
//!   the pixel they show does not depend on the desktop behind: A red, B blue, through the real
//!   effect graph (blur node and colour matrix);
//! * a wgpu `Scene` on the topmost DirectComposition target (`LayerDevice::from_visual`) with a green
//!   quad over sprite A.
//!
//! At 2 s sprite A switches to its opaque fallback colour (the "transparency effects off" path).
//! Screen pixels are read with GDI `GetPixel` after each step; exit code 1 when one is wrong.
//! The window goes on the secondary monitor when there is one, else on the primary.
//!
//! `cargo run -p dbb-win --example comp_glass`

use std::time::{Duration, Instant};

use dbb_glass::{
    wgpu, Fill, GlassParams, Gpu, ItemKind, LayerPipelines, Quad, RectF, Scene, SceneOutput, FORMAT,
};
use dbb_win::{
    comp::{
        CompHost, GlassLook, GlassSprite, GlassTarget, OverlayTarget, RectMode, Veil,
        REQUIRED_EX_STYLE,
    },
    dpi, monitor,
    surface::{LayerDevice, PresentRequest, WindowSurface},
};
use windows::{
    core::w,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Gdi::{GetDC, GetPixel, ReleaseDC},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DispatchMessageW, LoadCursorW,
            MsgWaitForMultipleObjects, PeekMessageW, RegisterClassExW, SetLayeredWindowAttributes,
            ShowWindow, TranslateMessage, IDC_ARROW, LWA_ALPHA, MSG, PM_REMOVE, QS_ALLINPUT,
            SW_SHOWNOACTIVATE, WM_ERASEBKGND, WM_MOUSEACTIVATE, WNDCLASSEXW, WS_EX_LAYERED,
            WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
        },
    },
};

const SIZE: [u32; 2] = [720, 120];

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(3), // MA_NOACTIVATE
        WM_ERASEBKGND => LRESULT(1),
        // SAFETY: forwarding the message this procedure was called with.
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

fn create_window(x: i32, y: i32) -> windows::core::Result<HWND> {
    // SAFETY: plain calls; the class name literal lives for the whole program.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class_name = w!("dbb-win-comp-glass");
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        });
        let hwnd = CreateWindowExW(
            REQUIRED_EX_STYLE
                | WS_EX_TOPMOST
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE
                | WS_EX_LAYERED
                | WS_EX_TRANSPARENT,
            class_name,
            w!("comp glass"),
            WS_POPUP,
            x,
            y,
            SIZE[0] as i32,
            SIZE[1] as i32,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA)?;
        Ok(hwnd)
    }
}

/// A look whose pixel is `colour` whatever is behind: veil amount 1, slope 0, and a blur node so
/// the whole graph is built.
fn solid_look(colour: [f32; 3], fallback: [f32; 3]) -> GlassLook {
    GlassLook {
        extra_sigma_px: 8.0,
        saturation: 1.0,
        veil: Veil {
            amount: 1.0,
            base: colour,
            slope: 0.0,
        },
        opacity: 1.0,
        fallback: [fallback[0], fallback[1], fallback[2], 1.0],
    }
}

/// Screen pixel as `[r, g, b]`.
fn pixel(x: i32, y: i32) -> [u8; 3] {
    // SAFETY: plain GDI calls on the screen DC, released before returning.
    unsafe {
        let dc = GetDC(None);
        let c = GetPixel(dc, x, y).0;
        ReleaseDC(None, dc);
        [
            (c & 0xff) as u8,
            ((c >> 8) & 0xff) as u8,
            ((c >> 16) & 0xff) as u8,
        ]
    }
}

struct Checks {
    failed: u32,
}

impl Checks {
    fn near(&mut self, what: &str, got: [u8; 3], want: [u8; 3]) {
        let ok = got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 3);
        println!(
            "{} {what}: got {got:?}, want {want:?}",
            if ok { "PASS" } else { "FAIL" }
        );
        if !ok {
            self.failed += 1;
        }
    }

    fn not(&mut self, what: &str, got: [u8; 3], unwanted: [u8; 3]) {
        let ok = !got.iter().zip(unwanted).all(|(a, b)| a.abs_diff(b) <= 3);
        println!(
            "{} {what}: got {got:?}, not {unwanted:?}",
            if ok { "PASS" } else { "FAIL" }
        );
        if !ok {
            self.failed += 1;
        }
    }
}

/// Waits until `deadline`, dispatching the window's messages (no polling: the wait wakes on
/// messages or at the deadline).
fn pump_until(deadline: Instant) {
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        // SAFETY: plain calls; `msg` is a live local.
        unsafe {
            MsgWaitForMultipleObjects(None, false, left.as_millis() as u32, QS_ALLINPUT);
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

fn describe(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// The two sprites: A red, resized by `set_rect`; B blue, a clip-only island.
fn add_sprites(glass: &GlassTarget) -> Result<(GlassSprite, GlassSprite), String> {
    let red = solid_look([0.8, 0.1, 0.1], [0.1, 0.3, 0.8]);
    let blue = solid_look([0.1, 0.1, 0.8], [0.0; 3]);
    // Sprite look from GlassParams as the shell will: just exercise the mapping.
    let _ = GlassLook::from_params(&GlassParams::default());
    let mut a: GlassSprite = glass.add_sprite(&red).map_err(describe)?;
    let mut b: GlassSprite = glass.add_sprite(&blue).map_err(describe)?;
    a.set_rect(
        RectF {
            x: 20.0,
            y: 20.0,
            w: 300.0,
            h: 80.0,
        },
        28.0,
    )
    .map_err(describe)?;
    b.set_mode(RectMode::ClipOnly).map_err(describe)?;
    b.set_bounds(RectF {
        x: 360.0,
        y: 20.0,
        w: 300.0,
        h: 80.0,
    })
    .map_err(describe)?;
    b.set_rect(
        RectF {
            x: 360.0,
            y: 20.0,
            w: 300.0,
            h: 80.0,
        },
        30.0,
    )
    .map_err(describe)?;
    Ok((a, b))
}

/// The green quad drawn over sprite A.
fn green_quad() -> ItemKind {
    ItemKind::Quad(Quad {
        rect: RectF {
            x: 60.0,
            y: 40.0,
            w: 40.0,
            h: 40.0,
        },
        corner_radius_px: 8.0,
        fill: Fill::Solid([0.1, 0.8, 0.2, 1.0]),
        image: None,
        opacity: 1.0,
    })
}

/// Draws the scene on the overlay's surface (once, when it has something to draw) and commits the visual.
fn present_scene(gpu: &Gpu, scene: &mut Scene, surface: &WindowSurface) -> Result<(), String> {
    if scene.prepare(gpu).map_err(describe)? {
        let frame = match surface.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            _ => return Err("surface not presentable".into()),
        };
        let view = frame.texture.create_view(&Default::default());
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        scene.encode_layer(&mut encoder, &view, None);
        gpu.queue.submit([encoder.finish()]);
        gpu.queue.present(frame);
    }
    debug_assert_eq!(surface.config.format, FORMAT);
    surface.commit_visual()
}

/// At 0.8 s: the veils, the quad over A and A's clipped corner.
fn check_start(checks: &mut Checks, x0: i32, y0: i32) {
    let (px, py) = (|lx: i32| x0 + lx, |ly: i32| y0 + ly);
    println!("-- 0.8 s");
    checks.near("sprite A (red veil)", pixel(px(250), py(60)), [204, 26, 26]);
    checks.near(
        "sprite B (blue veil, clip only)",
        pixel(px(600), py(60)),
        [26, 26, 204],
    );
    checks.near("wgpu quad over A", pixel(px(80), py(60)), [26, 204, 51]);
    checks.not(
        "A's rounded corner is clipped",
        pixel(px(21), py(21)),
        [204, 26, 26],
    );
}

/// At 1.5 s: B inside and outside its shrunk clip.
fn check_shrunk_clip(checks: &mut Checks, x0: i32, y0: i32) {
    let (px, py) = (|lx: i32| x0 + lx, |ly: i32| y0 + ly);
    println!("-- 1.5 s");
    checks.near(
        "B inside its shrunk clip",
        pixel(px(430), py(60)),
        [26, 26, 204],
    );
    checks.not(
        "B outside its shrunk clip",
        pixel(px(600), py(60)),
        [26, 26, 204],
    );
}

/// At 2.3 s: A on its opaque fallback colour, the quad still over it.
fn check_fallback(checks: &mut Checks, x0: i32, y0: i32) {
    let (px, py) = (|lx: i32| x0 + lx, |ly: i32| y0 + ly);
    println!("-- 2.3 s");
    checks.near(
        "sprite A, opaque fallback colour",
        pixel(px(250), py(60)),
        [26, 77, 204],
    );
    checks.near(
        "wgpu quad still over A",
        pixel(px(80), py(60)),
        [26, 204, 51],
    );
}

fn run() -> Result<u32, String> {
    dpi::make_dpi_aware();
    let mon = monitor::secondary_monitor()
        .or_else(|| monitor::monitor_at(0, 0))
        .ok_or("no monitor")?;
    let (x0, y0) = (
        mon.x + (mon.w as i32 - SIZE[0] as i32) / 2,
        mon.y + (mon.h as i32 - SIZE[1] as i32) / 2,
    );
    println!(
        "window at ({x0}, {y0}) on the {} monitor",
        if monitor::secondary_monitor().is_some() {
            "secondary"
        } else {
            "primary"
        }
    );

    let hwnd = create_window(x0, y0).map_err(describe)?;
    let host = CompHost::new().map_err(describe)?;
    let glass =
        GlassTarget::new(&host, hwnd, [SIZE[0] as f32, SIZE[1] as f32]).map_err(describe)?;
    let overlay = OverlayTarget::new(hwnd).map_err(describe)?;

    let (mut a, mut b) = add_sprites(&glass)?;

    // The wgpu side: the surface from the overlay's visual, a scene with one green quad.
    let (device, surface, choice) =
        LayerDevice::from_visual(&overlay, SIZE, "comp-glass", PresentRequest::AutoVsync)
            .map_err(describe)?;
    println!("present mode {:?}", choice.used);
    let gpu = &device.gpu;
    let pipelines = LayerPipelines::new(&gpu.device, &gpu.queue);
    let dummy = gpu.target("dummy backdrop", SIZE[0], SIZE[1]);
    let mut scene = Scene::new(
        gpu,
        &pipelines,
        &dummy,
        SceneOutput::Layer {
            origin: [0, 0],
            size: SIZE,
            clear: wgpu::Color::TRANSPARENT,
        },
    );
    scene.insert(10, green_quad());
    present_scene(gpu, &mut scene, &surface)?;
    host.commit().map_err(describe)?;

    // SAFETY: plain call on the window made above.
    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    let mut checks = Checks { failed: 0 };

    pump_until(at(800));
    check_start(&mut checks, x0, y0);
    pump_until(at(1000));
    // B's clip shrinks to the left half; the sprite stays at its bounds.
    b.set_rect(
        RectF {
            x: 360.0,
            y: 20.0,
            w: 150.0,
            h: 80.0,
        },
        30.0,
    )
    .map_err(describe)?;
    host.commit().map_err(describe)?;
    pump_until(at(1500));
    check_shrunk_clip(&mut checks, x0, y0);
    a.set_fallback(true).map_err(describe)?;
    host.commit().map_err(describe)?;
    pump_until(at(2300));
    check_fallback(&mut checks, x0, y0);
    pump_until(at(3000));
    // The window dies with the process; the overlay and the device drop after their surface.
    drop((a, b, glass));
    Ok(checks.failed)
}

fn main() {
    match run() {
        Ok(0) => println!("comp_glass: all checks passed"),
        Ok(n) => {
            println!("comp_glass: {n} check(s) failed");
            std::process::exit(1);
        }
        Err(e) => {
            eprintln!("comp_glass: {e}");
            std::process::exit(2);
        }
    }
}
