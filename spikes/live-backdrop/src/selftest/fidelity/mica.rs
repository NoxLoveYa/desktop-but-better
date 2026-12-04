//! LB2b-2: the Mica / acrylic gap of the thumbnail mirror, on an ordinary app window.
//!
//! LB2b-1 found that a thumbnail carries a window's own surface and not the backdrop material DWM
//! composes under it at screen time (the translucent Windows taskbar: the dock read 33.3 dB). This
//! test measures the same thing on a window anyone can make: a framed window of ours with
//! `DWMWA_SYSTEMBACKDROP_TYPE` set (Mica, Mica Alt, acrylic; none as the control), with the material on
//! the title bar only or, through `DwmExtendFrameIntoClientArea`, on the whole window, at the top edge
//! of the monitor under the top bar so the window lies in the mirror's region. The title-bar strip and
//! the interior of the window, in the mirror frame of the same compositor frame as a clean monitor
//! grab, are compared with the grab: PSNR, largest difference and the mean colour of both, inactive and
//! active (a material draws differently in an inactive window). A measurement, not a gate: only the
//! control (no material) has to match.

use std::ffi::c_void;

use windows::Win32::{
    Foundation::HWND,
    Graphics::Dwm::{
        DwmSetWindowAttribute, DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TABBEDWINDOW,
        DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWM_SYSTEMBACKDROP_TYPE,
    },
};

use dbb_win::backdrop::{windows_set::frame_bounds, Region};

use super::frames::{clean_grab, matching_frame, prepare};
use crate::{
    harness::os::{force_foreground, foreground, hwnd_from_value},
    measure::anim_actor::client_rect_on_screen,
    selftest::{
        support::analysis::{crop, diff_area, psnr},
        Report, TestEnv,
    },
    stage::{Content, Stage, StageStyle},
};

/// Window size of the test window.
const WIDTH: u32 = 400;
const HEIGHT: u32 = 300;

/// One window variant of the test.
struct Variant {
    name: &'static str,
    backdrop: DWM_SYSTEMBACKDROP_TYPE,
    /// `DwmExtendFrameIntoClientArea` with margins of -1: the material covers the whole window (an app
    /// like Settings or Terminal), not only the title bar.
    extended: bool,
}

/// The variants, the first one the control (no material). The extended ones come last.
fn variants() -> [Variant; 7] {
    let v = |name, backdrop, extended| Variant {
        name,
        backdrop,
        extended,
    };
    [
        v("none (control)", DWMSBT_NONE, false),
        v("Mica, title bar", DWMSBT_MAINWINDOW, false),
        v("Mica Alt (tabbed), title bar", DWMSBT_TABBEDWINDOW, false),
        v(
            "acrylic (transient), title bar",
            DWMSBT_TRANSIENTWINDOW,
            false,
        ),
        v("Mica, whole window", DWMSBT_MAINWINDOW, true),
        v("Mica Alt, whole window", DWMSBT_TABBEDWINDOW, true),
        v("acrylic, whole window", DWMSBT_TRANSIENTWINDOW, true),
    ]
}

fn set_backdrop(hwnd: isize, kind: DWM_SYSTEMBACKDROP_TYPE) -> Result<(), String> {
    unsafe {
        DwmSetWindowAttribute(
            hwnd_from_value(hwnd),
            DWMWA_SYSTEMBACKDROP_TYPE,
            &kind as *const _ as *const c_void,
            std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        )
    }
    .map_err(|e| format!("DWMWA_SYSTEMBACKDROP_TYPE: {e}"))
}

/// `MARGINS` of `dwmapi.h`; the `windows` crate keeps it behind a feature (`Win32_UI_Controls`) the
/// workspace does not enable, so it is declared here with the one function that takes it.
#[repr(C)]
struct Margins {
    left: i32,
    right: i32,
    top: i32,
    bottom: i32,
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmExtendFrameIntoClientArea(hwnd: HWND, margins: *const Margins) -> windows::core::HRESULT;
}

/// Extends the frame over the whole client area (`on`) or takes it back.
fn extend_frame(hwnd: isize, on: bool) {
    let m = if on { -1 } else { 0 };
    let margins = Margins {
        left: m,
        right: m,
        top: m,
        bottom: m,
    };
    let _ = unsafe { DwmExtendFrameIntoClientArea(hwnd_from_value(hwnd), &margins) };
}

/// Mean RGB of a BGRA buffer.
fn mean_rgb(bgra: &[u8]) -> [f64; 3] {
    let n = (bgra.len() / 4).max(1) as f64;
    let mut sum = [0u64; 3];
    for p in bgra.as_chunks::<4>().0 {
        sum[0] += u64::from(p[2]);
        sum[1] += u64::from(p[1]);
        sum[2] += u64::from(p[0]);
    }
    [sum[0] as f64 / n, sum[1] as f64 / n, sum[2] as f64 / n]
}

fn db_text(db: f64) -> String {
    if db.is_infinite() {
        "inf".to_string()
    } else {
        format!("{db:.1}")
    }
}

/// A rectangle inside the region in region-local pixels `(x0, y0, x1, y1)`: screen rectangle
/// `(left, top, right, bottom)` clipped to the region, `None` when they do not meet.
pub fn in_region(screen: (i32, i32, i32, i32), region: Region) -> Option<(u32, u32, u32, u32)> {
    let (left, top, right, bottom) = screen;
    let x0 = (left - region.x).max(0);
    let y0 = (top - region.y).max(0);
    let x1 = (right - region.x).min(region.w as i32);
    let y1 = (bottom - region.y).min(region.h as i32);
    (x1 > x0 && y1 > y0).then_some((x0 as u32, y0 as u32, x1 as u32, y1 as u32))
}

/// What one zone of the mirror frame looks like against the clean grab.
struct ZoneResult {
    db: f64,
    max: u8,
    over: u64,
    mirror: [f64; 3],
    screen: [f64; 3],
}

fn judge(source: &[u8], clean: &[u8], w: u32, zone: (u32, u32, u32, u32)) -> ZoneResult {
    let (s, c) = (crop(source, w, zone), crop(clean, w, zone));
    let (db, max) = psnr(&s, &c);
    let (over, _) = diff_area(&s, &c, zone.2 - zone.0, 8);
    ZoneResult {
        db,
        max,
        over,
        mirror: mean_rgb(&s),
        screen: mean_rgb(&c),
    }
}

fn zone_text(z: &ZoneResult) -> String {
    format!(
        "{} dB, max {}, {} px over 8 levels, mean RGB mirror ({:.0}, {:.0}, {:.0}) screen ({:.0}, {:.0}, {:.0})",
        db_text(z.db),
        z.max,
        z.over,
        z.mirror[0],
        z.mirror[1],
        z.mirror[2],
        z.screen[0],
        z.screen[1],
        z.screen[2]
    )
}

pub fn run(env: &TestEnv) -> Report {
    let mut rep = Report::new("LB2b-2: Mica / acrylic fidelity of the thumbnail mirror");
    if env.source_name != "mirror-thumbs" {
        return rep
            .abort("run with --source mirror-thumbs (the gap is a property of its thumbnails)");
    }
    let (region, mon) = (env.layout.region, env.monitor);
    let Some(stage) = env.stage.as_ref() else {
        return rep.abort("no stage window");
    };
    prepare(env);
    // The window's top edge at the monitor's top edge, in the middle of the region: its title bar is
    // under the top bar. Black client: transparent where the frame is extended into it.
    let rect = Region {
        x: region.x + (region.w / 2) as i32 - (WIDTH / 2) as i32,
        y: mon.y,
        w: WIDTH,
        h: HEIGHT,
    };
    let framed = match Stage::start_styled(&env.registry, rect, Content::Black, StageStyle::Framed)
    {
        Ok(s) => s,
        Err(e) => return rep.abort(format!("framed window: {e}")),
    };
    framed.place_below(stage.hwnd());
    stage.place_below(framed.hwnd());
    let previous = foreground();
    let h = framed.hwnd();
    let (Some(frame), Some(client)) = (frame_bounds(h), client_rect_on_screen(h)) else {
        return rep.abort("no frame or client rectangle for the test window");
    };
    let bar = (frame.left, frame.top, frame.right, client.top);
    let inside = (frame.left, client.top, frame.right, frame.bottom);
    let (Some(strip), Some(body)) = (in_region(bar, region), in_region(inside, region)) else {
        return rep.abort("the window is not in the region");
    };
    rep.line(format!(
        "window frame ({}, {})-({}, {}), client top {}; title-bar strip {}x{} px, window interior in the region {}x{} px; region {}x{} ({} bar)",
        frame.left,
        frame.top,
        frame.right,
        frame.bottom,
        client.top,
        strip.2 - strip.0,
        strip.3 - strip.1,
        body.2 - body.0,
        body.3 - body.1,
        region.w,
        region.h,
        env.args.bar.name()
    ));
    rep.line("each line: title-bar strip, then the window interior below it (inside the region), mirror frame against a clean grab of the same compositor frame");

    let mut control_ok = true;
    let mut measured = 0;
    for variant in variants() {
        if let Err(e) = set_backdrop(h, variant.backdrop) {
            rep.line(format!("{}: {e}", variant.name));
            continue;
        }
        extend_frame(h, variant.extended);
        for active in [false, true] {
            let state = if active { "active" } else { "inactive" };
            if active {
                let _ = force_foreground(hwnd_from_value(h));
            }
            env.sleep(500);
            // Three measurements, the best of them: a live wallpaper behind the rest of the region moves.
            let mut best: Option<(ZoneResult, ZoneResult)> = None;
            for _ in 0..3 {
                let (clean, grab_time) = match clean_grab(env) {
                    Ok(c) => c,
                    Err(e) => return rep.abort(e),
                };
                let Some((source, frame_region, _)) = matching_frame(env, grab_time, &clean) else {
                    return rep.abort("the source delivered no frame");
                };
                if frame_region != region {
                    return rep.abort("the source frame has the wrong region");
                }
                let both = (
                    judge(&source, &clean, region.w, strip),
                    judge(&source, &clean, region.w, body),
                );
                if best
                    .as_ref()
                    .is_none_or(|b| both.0.db + both.1.db > b.0.db + b.1.db)
                {
                    best = Some(both);
                }
            }
            let Some((bar_result, body_result)) = best else {
                continue;
            };
            measured += 1;
            rep.line(format!(
                "  {:<31} {state:<8}: title bar {}\n{:>47}interior  {}",
                variant.name,
                zone_text(&bar_result),
                "",
                zone_text(&body_result)
            ));
            if variant.name.starts_with("none") {
                control_ok &= bar_result.db >= 50.0 && body_result.db >= 50.0;
            }
        }
    }
    extend_frame(h, false);
    let _ = set_backdrop(h, DWMSBT_NONE);
    if previous != 0 {
        let _ = force_foreground(hwnd_from_value(previous));
    }
    // The control must be exact, or the comparison measures something else.
    rep.check(
        "control (no backdrop material): the window matches the screen (>= 50 dB in both zones)",
        measured > 0 && control_ok,
        format!("{measured} measurements"),
    );
    rep
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_rectangle_is_clipped_to_the_region() {
        let region = Region {
            x: -10,
            y: -10,
            w: 2580,
            h: 57,
        };
        // The title bar of a window at the top of the monitor, down to y = 31.
        assert_eq!(
            in_region((800, 0, 1200, 31), region),
            Some((810, 10, 1210, 41))
        );
        // A rectangle below the region is not in it.
        assert!(in_region((800, 100, 1200, 131), region).is_none());
        // Clipped at the region's edges.
        let wide = in_region((-50, -5, 3000, 40), region).expect("clipped");
        assert_eq!((wide.0, wide.2), (0, 2580));
        assert_eq!((wide.1, wide.3), (5, 50));
    }
    #[test]
    fn the_mean_colour_is_per_channel() {
        let bgra = [10, 20, 30, 255, 30, 40, 50, 255];
        assert_eq!(mean_rgb(&bgra), [40.0, 30.0, 20.0]);
    }
}
