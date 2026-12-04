//! LB2 fidelity detail, window shadows and frames: a normal framed window (title bar, frame,
//! rounded corners, DWM shadow) stands behind the glass with its left edge in the middle of
//! the region. The source frame of the same compositor frame as a clean monitor grab is held
//! against it in four zones, left to right: the region clear of the window, the shadow just
//! left of the window rectangle, the window's invisible resize border (inside the rectangle,
//! outside the visible frame) and the visible window. Rows are limited to the part of the
//! window that is on the monitor. A thumbnail has no shadow, so the shadow zone is expected
//! to differ; the window zone must not.

use std::ffi::c_void;

use windows::Win32::{
    Foundation::RECT,
    Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS},
};

use super::{
    analysis::{crop, diff_area, psnr},
    dump::write_bmp,
    fidelity::{clean_grab, matching_frame, prepare},
    Report, TestEnv,
};
use crate::{
    layout::Region,
    stage::{Content, Stage, StageStyle},
    sys::win::hwnd_from_value,
    wgc::valid_rect,
    windows_set::window_rect,
};

/// Width of the shadow zone, left of the window rectangle.
const SHADOW_PX: i32 = 24;

fn db_text(db: f64) -> String {
    if db.is_infinite() {
        "inf".to_string()
    } else {
        format!("{db:.1}")
    }
}

pub fn run(env: &TestEnv) -> Report {
    let mut rep = Report::new("LB2 fidelity: window shadow and frame");
    let region = env.layout.region;
    let mon = env.monitor;
    // A framed window whose left edge is the middle of the region, taller than the region.
    let rect = Region {
        x: region.x + (region.w / 2) as i32,
        y: (region.y - 40).max(mon.y),
        w: 400,
        h: region.h + 80,
    };
    let framed =
        match Stage::start_styled(&env.registry, rect, Content::Stripe(3), StageStyle::Framed) {
            Ok(s) => s,
            Err(e) => return rep.abort(format!("framed stage: {e}")),
        };
    let Some(stage) = env.stage.as_ref() else {
        return rep.abort("no stage window");
    };
    // Both below the mirror, the framed window on top of the bars.
    framed.place_below(stage.hwnd());
    stage.place_below(framed.hwnd());
    env.sleep(300);
    prepare(env);
    env.registry.check("running");

    let (clean, grab_time) = match clean_grab(env) {
        Ok(c) => c,
        Err(e) => return rep.abort(e),
    };
    let Some((source, frame_region, dt)) = matching_frame(env, grab_time, &clean) else {
        return rep.abort("the source delivered no frame");
    };
    if frame_region != region {
        return rep.abort("the source frame has the wrong region");
    }
    rep.line(format!(
        "source frame captured {:.2} ms from the clean grab's compositor frame",
        dt as f64 / 10_000.0
    ));

    let hwnd = framed.hwnd();
    let Some(win) = window_rect(hwnd) else {
        return rep.abort("no window rectangle for the framed window");
    };
    let mut vis = RECT::default();
    let visible_ok = unsafe {
        DwmGetWindowAttribute(
            hwnd_from_value(hwnd),
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut vis as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        )
    }
    .is_ok();
    rep.line(format!(
        "framed window rect ({}, {})-({}, {}); visible frame bounds ({}, {})-({}, {}) (DwmGetWindowAttribute ok {visible_ok}); region ({}, {}) {}x{}",
        win.left, win.top, win.right, win.bottom, vis.left, vis.top, vis.right, vis.bottom,
        region.x, region.y, region.w, region.h
    ));

    // Rows: the part of the window that is on the monitor, region-local.
    let Some((_, vy0, _, vy1)) = valid_rect(region, &mon) else {
        return rep.abort("the region is not on the monitor");
    };
    let rel_y = |y: i32| (y - region.y).clamp(0, region.h as i32) as u32;
    let (y0, y1) = (vy0.max(rel_y(win.top)), vy1.min(rel_y(vis.bottom.max(win.top))));
    // Columns, region-local.
    let rel_x = |x: i32| (x - region.x).clamp(0, region.w as i32) as u32;
    let (win_l, vis_l, vis_r) = (rel_x(win.left), rel_x(vis.left), rel_x(vis.right));
    let zones = [
        ("clear of the window (live content, same compositor frame)", 0, rel_x(win.left - SHADOW_PX)),
        ("shadow (24 px left of the window rect)", rel_x(win.left - SHADOW_PX), win_l),
        ("invisible resize border (in the rect, outside the frame)", win_l, vis_l.max(win_l)),
        ("visible window", vis_l.max(win_l), vis_r),
    ];
    let mut window_zone = None;
    for (name, x0, x1) in zones {
        if x1 <= x0 || y1 <= y0 {
            rep.line(format!("  {name}: empty zone"));
            continue;
        }
        let rect = (x0, y0, x1, y1);
        let (a, b) = (crop(&source, region.w, rect), crop(&clean, region.w, rect));
        let (db, max) = psnr(&a, &b);
        let (count, _) = diff_area(&a, &b, x1 - x0, 8);
        rep.line(format!(
            "  {name} (x {x0}..{x1}, rows {y0}..{y1}): PSNR {} dB, max difference {max}, {count} of {} pixels differ by more than 8",
            db_text(db),
            (x1 - x0) * (y1 - y0)
        ));
        if name == "visible window" {
            window_zone = Some((db, max));
        }
    }
    let (db, max) = psnr(&source, &clean);
    let (count, bbox) = diff_area(&source, &clean, region.w, 8);
    rep.line(format!(
        "  whole region: PSNR {} dB, max difference {max}, {count} pixels differ by more than 8{}",
        db_text(db),
        bbox.map_or(String::new(), |(a, b, c, d)| format!(" (box x {a}..{c}, y {b}..{d})"))
    ));
    for (name, bgra) in [("source", &source), ("clean", &clean)] {
        let path = env.out_path(&format!("shadow-{}-{name}.bmp", env.source_slug()));
        match write_bmp(&path, region.w, region.h, bgra) {
            Ok(()) => rep.line(format!("picture: {}", path.display())),
            Err(e) => rep.line(format!("could not write {}: {e}", path.display())),
        }
    }

    // Judged: the visible window must match (the gate is 40 dB and 8 levels over the window).
    match window_zone {
        Some((db, max)) => rep.check(
            "visible window: PSNR >= 40 dB and max difference <= 8 levels",
            db >= 40.0 && max <= 8,
            format!("{} dB, max {max}", db_text(db)),
        ),
        None => rep.check("visible window zone exists", false, "empty"),
    }
    rep
}
