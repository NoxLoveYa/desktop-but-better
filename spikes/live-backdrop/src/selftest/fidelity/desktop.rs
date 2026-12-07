//! LB2 gate, desktop: what does a DWM thumbnail of the desktop window (`Progman`) show on this
//! build: the wallpaper, the icons, a live wallpaper? The class tree under `Progman` and
//! `WorkerW` is printed; a hidden window the size of `Progman` holds one thumbnail of it at 1:1,
//! is captured with `CreateForWindow`, and the picture is written to `out/` and summarised
//! (luma mean and standard deviation, distinct colours, and the share of pixels that are
//! pure black).
//!
//! Judged: the thumbnail is a picture (luma std > 2). That it is the *right* picture is for the
//! eye: open `out/desktop-progman.bmp` (a screen grab cannot say, the owner's windows cover the
//! desktop).

use std::{
    collections::HashSet,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use std::ffi::c_void;

use windows::Win32::{
    Foundation::{HWND, RECT},
    UI::WindowsAndMessaging::DestroyWindow,
};

use dbb_win::backdrop::{
    capture::{item_for_window, CaptureSession, D3d, LocalRect, Reader, SessionOptions},
    mirror_window::create_hidden_window,
    thumbs::{Posing, ThumbSet},
    windows_set::{class_name, top_level_windows, window_rect, WinEntry},
    Region,
};
use dbb_win::window::is_cloaked as hwnd_is_cloaked;

use crate::{
    harness::{
        os::{hwnd_from_value, set_cloak},
        shared::{lock, ErrText},
    },
    selftest::{
        support::{analysis::frame_stats, dump::write_bmp},
        Report, TestEnv,
    },
};

fn is_cloaked(h: isize) -> bool {
    hwnd_is_cloaked(hwnd_from_value(h))
}

/// The tree under the desktop windows (`Progman`, `WorkerW`), for the LB2 desktop gate.
pub fn desktop_tree() -> Vec<String> {
    use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, GetWindowRect};
    let mut lines = Vec::new();
    for h in top_level_windows() {
        let class = class_name(h);
        if class != "Progman" && class != "WorkerW" {
            continue;
        }
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(HWND(h as *mut c_void), &mut r) };
        lines.push(format!(
            "top-level 0x{h:X} {class} ({},{})-({},{}) visible {} cloaked {}",
            r.left,
            r.top,
            r.right,
            r.bottom,
            unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(HWND(h as *mut c_void)) }.as_bool(),
            is_cloaked(h)
        ));
        unsafe extern "system" fn add(
            child: HWND,
            lparam: windows::Win32::Foundation::LPARAM,
        ) -> windows::core::BOOL {
            // Safety: `lparam` is the `&mut Vec<isize>` of `desktop_tree`.
            let list = unsafe { &mut *(lparam.0 as *mut Vec<isize>) };
            list.push(child.0 as isize);
            windows::core::BOOL(1)
        }
        let mut children: Vec<isize> = Vec::new();
        let _ = unsafe {
            EnumChildWindows(
                Some(HWND(h as *mut c_void)),
                Some(add),
                windows::Win32::Foundation::LPARAM(&mut children as *mut Vec<isize> as isize),
            )
        };
        for c in children {
            let mut cr = RECT::default();
            let _ = unsafe { GetWindowRect(HWND(c as *mut c_void), &mut cr) };
            lines.push(format!(
                "    child 0x{c:X} {} ({},{})-({},{})",
                class_name(c),
                cr.left,
                cr.top,
                cr.right,
                cr.bottom
            ));
        }
    }
    lines
}



pub fn run(env: &TestEnv) -> Report {
    let mut rep = Report::new("LB2 gate: the desktop (Progman) thumbnail");
    rep.line("desktop window tree:");
    for line in desktop_tree() {
        rep.line(format!("  {line}"));
    }
    let Some(progman) = top_level_windows()
        .into_iter()
        .find(|&h| class_name(h) == "Progman")
    else {
        return rep.abort("no Progman window");
    };
    let Some(rect) = window_rect(progman) else {
        return rep.abort("no rectangle for Progman");
    };
    let region = Region {
        x: rect.left,
        y: rect.top,
        w: rect.width() as u32,
        h: rect.height() as u32,
    };
    rep.line(format!(
        "Progman 0x{progman:X} rect ({}, {})-({}, {}) = {}x{}, cloaked {}",
        rect.left, rect.top, rect.right, rect.bottom, region.w, region.h, is_cloaked(progman)
    ));

    // A hidden window the size of Progman, off every monitor, cloaked.
    let hwnd = match create_hidden_window(region) {
        Ok(h) => h,
        Err(e) => return rep.abort(e),
    };
    let dest = hwnd.0 as isize;
    env.registry.register("desktop probe", dest);
    let _ = set_cloak(hwnd, true);
    let mut set = ThumbSet::new(dest, region, true);
    let registered = set.apply(
        &[WinEntry {
            hwnd: progman,
            rect,
            culled: false,
        }],
        &Posing::none(),
    );
    rep.line(format!("thumbnail of Progman registered: {registered} (refused {})", set.refused));
    env.sleep(300);

    let result = capture_last(dest, (region.w, region.h), Duration::from_millis(600));
    env.registry.check("running");
    env.registry.unregister(dest);
    drop(set);
    let _ = unsafe { DestroyWindow(hwnd) };
    let bgra = match result {
        Ok(b) => b,
        Err(e) => return rep.abort(format!("capture of the probe window: {e}")),
    };

    let stats = frame_stats(&bgra);
    let mut colours = HashSet::new();
    let mut black = 0u64;
    for p in bgra.as_chunks::<4>().0.iter().step_by(7) {
        colours.insert([p[0], p[1], p[2]]);
        if p[0] == 0 && p[1] == 0 && p[2] == 0 {
            black += 1;
        }
    }
    let sampled = bgra.len() as u64 / 4 / 7;
    rep.line(format!(
        "captured {}x{}: luma mean {:.1}, std {:.2}, alpha min {}, {} distinct colours in every 7th pixel, {:.1} % pure black",
        region.w,
        region.h,
        stats.luma_mean,
        stats.luma_std,
        stats.alpha_min,
        colours.len(),
        100.0 * black as f64 / sampled.max(1) as f64
    ));
    let path = env.out_path("desktop-progman.bmp");
    match write_bmp(&path, region.w, region.h, &bgra) {
        Ok(()) => rep.line(format!("picture: {}", path.display())),
        Err(e) => rep.line(format!("could not write {}: {e}", path.display())),
    }
    rep.check(
        "the Progman thumbnail is a picture, not a fill (luma std > 2)",
        stats.luma_std > 2.0,
        format!("std {:.2}", stats.luma_std),
    );
    rep
}

/// Captures `hwnd` for `window` and returns the last frame as BGRA (`size` pixels).
fn capture_last(hwnd: isize, size: (u32, u32), window: Duration) -> Result<Vec<u8>, String> {
    type Slot = (Mutex<Option<Vec<u8>>>, Condvar);
    let slot: Arc<Slot> = Arc::new((Mutex::new(None), Condvar::new()));
    let handler_slot = slot.clone();
    let mut reader = Reader::default();
    let session = CaptureSession::start(
        D3d::new().text()?,
        item_for_window(hwnd).text()?,
        SessionOptions {
            min_update_100ns: Some(10_000),
            buffers: 2,
            every_frame: false,
            dirty_report: false,
        },
        move |d3d, frame| {
            let rect = LocalRect {
                x: 0,
                y: 0,
                w: size.0,
                h: size.1,
            };
            if let Some(bgra) = reader.read(d3d, &frame.texture, frame.size, rect, Vec::new()) {
                let (cell, ready) = &*handler_slot;
                *lock(cell) = Some(bgra);
                ready.notify_all();
            }
        },
    )
    .text()?;
    let (cell, ready) = &*slot;
    let started = Instant::now();
    let mut guard = lock(cell);
    while guard.is_none() && started.elapsed() < Duration::from_secs(3) {
        guard = ready
            .wait_timeout(guard, Duration::from_millis(100))
            .map(|(g, _)| g)
            .unwrap_or_else(|p| p.into_inner().0);
    }
    drop(guard);
    // Let the pool deliver a few more frames: the first can be empty.
    std::thread::sleep(window);
    drop(session);
    let frame = lock(cell).take();
    frame.ok_or_else(|| "no frame within 3 s".to_string())
}
