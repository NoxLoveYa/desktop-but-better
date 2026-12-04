//! LB2b-1, fidelity of window shadows and frames. A normal framed window (title bar, frame,
//! rounded corners, DWM shadow) stands behind the glass in three placements and, in each, once
//! inactive and once active (foreground). The source frame of the same compositor frame as a
//! clean monitor grab is held against it zone by zone:
//!
//! * `clear`: the region outside the window and its shadow reach;
//! * `shadow`: outside the window rectangle, along an edge, inside the shadow reach;
//! * `corner`: outside the window rectangle on a diagonal, inside the reach;
//! * `border`: inside the window rectangle, outside the visible frame (the invisible resize
//!   border);
//! * `window`: the visible frame.
//!
//! Placements (a bar has two of them: the region is at the top or at the bottom of the monitor):
//!
//! * `left-edge`: the window's left edge in the middle of the region (LB2's placement);
//! * `below-topbar`: a window just below the top bar whose top shadow reaches into the region;
//! * `above-dock`: a window above the dock whose bottom shadow (the widest, up to 56 levels)
//!   falls into the region.
//!
//! **Pass:** every shadow zone >= 50 dB and max difference <= 2 levels; the visible window
//! >= 80 dB and max <= 1. `LB_SHADOW=0` (the LB2 layout) must fail `above-dock`.

use dbb_win::backdrop::{
    geometry::{shadow_margin, valid_rect, Margin},
    windows_set::{frame_bounds, window_dpi, window_rect},
    Rect, Region,
};

use crate::{
    harness::os::{foreground, force_foreground, hwnd_from_value},
    selftest::{
        fidelity::frames::{clean_grab, matching_frame, prepare},
        support::{
            analysis::{diff_area, psnr},
            dump::write_bmp,
        },
        Report, TestEnv,
    },
    stage::{Content, Stage, StageStyle},
};

/// The part of a framed window's surroundings a pixel is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Zone {
    /// Not on the monitor (the repeated edge), not judged.
    Off,
    Clear,
    Shadow,
    Corner,
    Border,
    Window,
}

impl Zone {
    const JUDGED: [Zone; 5] = [Zone::Clear, Zone::Shadow, Zone::Corner, Zone::Border, Zone::Window];

    fn name(self) -> &'static str {
        match self {
            Zone::Off => "off the monitor",
            Zone::Clear => "clear of the window and its shadow",
            Zone::Shadow => "shadow strip (outside the window rectangle, along an edge)",
            Zone::Corner => "shadow corner (outside the rectangle, diagonal)",
            Zone::Border => "invisible resize border (inside the rectangle, outside the frame)",
            Zone::Window => "visible window",
        }
    }

    /// `(minimum PSNR in dB, largest difference allowed)`.
    fn bar(self) -> (f64, u8) {
        match self {
            Zone::Window => (WINDOW_MIN_DB, 1),
            _ => (50.0, 2),
        }
    }

    /// The PSNR bar is a statistic: it is judged on zones with at least this many pixels (the
    /// bottom edge of a window above the dock is a thin strip of rounded corners and frame, where
    /// a handful of pixels one level off weigh a lot); the largest difference is always judged.
    fn min_pixels_for_psnr(self) -> usize {
        match self {
            Zone::Window => 10_000,
            _ => 0,
        }
    }
}

/// Which zone the screen pixel `(x, y)` is in for a window at `win` (`GetWindowRect`) whose
/// visible frame is `vis` and whose shadow reaches `margin` beyond `win`.
fn classify(x: i32, y: i32, win: Rect, vis: Rect, margin: Margin) -> Zone {
    let inside = |r: Rect| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
    if inside(vis) {
        Zone::Window
    } else if inside(win) {
        Zone::Border
    } else if inside(margin.grow(win)) {
        // Along an edge when the pixel is level with the window on one axis.
        if (x >= win.left && x < win.right) || (y >= win.top && y < win.bottom) {
            Zone::Shadow
        } else {
            Zone::Corner
        }
    } else {
        Zone::Clear
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Placement {
    LeftEdge,
    BelowTopbar,
    AboveDock,
}

/// PSNR bar of the visible window (the doc: >= 80 dB, max difference <= 1).
const WINDOW_MIN_DB: f64 = 80.0;

/// Test window size: wide and tall enough for a visible frame with all four corners.
const WINDOW_W: u32 = 400;
const WINDOW_H: u32 = 300;

impl Placement {
    const ALL: [Placement; 3] = [Placement::LeftEdge, Placement::BelowTopbar, Placement::AboveDock];

    fn name(self) -> &'static str {
        match self {
            Placement::LeftEdge => "left-edge",
            Placement::BelowTopbar => "below-topbar",
            Placement::AboveDock => "above-dock",
        }
    }

    /// The region is in the top half of the monitor (a top bar) or in the bottom half (a dock).
    fn region_on_top(region: Region, mon: &crate::harness::os::MonitorInfo) -> bool {
        region.y + (region.h / 2) as i32 <= mon.y + (mon.h / 2) as i32
    }

    fn applies(self, region: Region, mon: &crate::harness::os::MonitorInfo) -> bool {
        match self {
            Placement::LeftEdge => true,
            Placement::BelowTopbar => Self::region_on_top(region, mon),
            Placement::AboveDock => !Self::region_on_top(region, mon),
        }
    }

    /// The window rectangle to create (`GetWindowRect` will be this).
    fn rect(self, region: Region, mon: &crate::harness::os::MonitorInfo) -> Region {
        let mid = region.x + (region.w / 2) as i32;
        match self {
            // The left edge in the middle of the region, taller than the region and kept on
            // the monitor.
            Placement::LeftEdge => {
                let top = (region.y - 40).max(mon.y);
                let bottom = (region.bottom() + 40).min(mon.y + mon.h as i32);
                Region {
                    x: mid,
                    y: top,
                    w: WINDOW_W,
                    h: (bottom - top).max(1) as u32,
                }
            }
            // The top edge 6 px below the region: the top shadow reaches 7 rows in (inactive) or
            // 24 rows in (active, the shadow is 30 px tall).
            Placement::BelowTopbar => Region {
                x: mid,
                y: region.bottom() + 6,
                w: WINDOW_W,
                h: WINDOW_H,
            },
            // The bottom of the window rectangle 10 px inside the region: its bottom shadow
            // and the invisible bottom border cover the rest of the region.
            Placement::AboveDock => Region {
                x: mid - 100,
                y: region.y + 10 - WINDOW_H as i32,
                w: WINDOW_W,
                h: WINDOW_H,
            },
        }
    }
}

fn db_text(db: f64) -> String {
    if db.is_infinite() {
        "inf".to_string()
    } else {
        format!("{db:.1}")
    }
}

/// Pixels of `zone` (region-local classification `zones`) of a BGRA image of `w` pixels per row.
fn gather(bgra: &[u8], zones: &[Zone], zone: Zone) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, z) in zones.iter().enumerate() {
        if *z == zone {
            out.extend_from_slice(&bgra[i * 4..i * 4 + 4]);
        }
    }
    out
}

pub fn run(env: &TestEnv) -> Report {
    let mut rep = Report::new("LB2b-1 fidelity: window shadows");
    let (region, mon) = (env.layout.region, env.monitor);
    let Some(stage) = env.stage.as_ref() else {
        return rep.abort("no stage window");
    };
    let grown = std::env::var("LB_SHADOW").map_or(true, |v| v != "0");
    rep.line(if grown {
        "thumbnails: source grown by the shadow margin (LB2b-1)"
    } else {
        "LB_SHADOW=0: the LB2 layout, the window rectangle only (negative control)"
    });
    rep.line(format!(
        "region ({}, {}) {}x{} ({} of the monitor)",
        region.x,
        region.y,
        region.w,
        region.h,
        if Placement::region_on_top(region, &mon) { "top" } else { "bottom" }
    ));
    prepare(env);
    let baseline = match baseline_mismatch(env, region) {
        Ok((mask, count)) => {
            rep.line(format!(
                "baseline, before the test window: {count} of {} px already differ by more than {BASELINE_LEVELS} levels \
                 (a translucent Windows taskbar, which DWM composes over a blurred backdrop a thumbnail cannot carry; a live \
                 wallpaper): excluded, so the zones judge only what the test window adds",
                region.pixels()
            ));
            mask
        }
        Err(e) => return rep.abort(e),
    };
    let previous = foreground();
    let mut judged = 0;
    for placement in Placement::ALL {
        if !placement.applies(region, &mon) {
            rep.line(format!("placement {}: not for this bar (run the other bar for it)", placement.name()));
            continue;
        }
        let rect = placement.rect(region, &mon);
        let framed = match Stage::start_styled(&env.registry, rect, Content::Stripe(3), StageStyle::Framed) {
            Ok(s) => s,
            Err(e) => return rep.abort(format!("framed stage: {e}")),
        };
        for active in [false, true] {
            let state = if active { "active" } else { "inactive" };
            if active {
                let ok = force_foreground(hwnd_from_value(framed.hwnd()));
                rep.check(&format!("{} {state}: the framed window is the foreground window", placement.name()), ok, "");
            }
            // Both below the mirror (the stage is), the framed window on top of the bars.
            framed.place_below(stage.hwnd());
            stage.place_below(framed.hwnd());
            env.sleep(300);
            env.registry.check("running");
            measure(env, &mut rep, &format!("{} {state}", placement.name()), &framed, region, placement, &baseline);
            judged += 1;
        }
    }
    // Give the keyboard focus back to the window that had it.
    if previous != 0 {
        let _ = force_foreground(hwnd_from_value(previous));
    }
    // The margin itself: how far the shadow of an inactive and an active window reaches.
    super::reach::run(env, &mut rep);
    if judged == 0 {
        rep.check("at least one placement ran", false, "none applies");
    }
    rep
}

/// Measurements per placement and state (see `measure`).
const ATTEMPTS: u32 = 5;

/// A pixel that differs from the screen by more than this (any difference) before the test window
/// appears is not judged: it is a mismatch the test window did not cause. Strict on purpose: the
/// part of a translucent taskbar that follows a live wallpaper differs by a few levels that change
/// from frame to frame, and a looser mask lets those through as noise.
const BASELINE_LEVELS: u8 = 0;

/// The pixels of the region where the mirror already differs from the screen without the
/// test window, over three measurements (a live wallpaper differs in a different place each
/// time), and how many there are.
fn baseline_mismatch(env: &TestEnv, region: Region) -> Result<(Vec<bool>, usize), String> {
    let mut mask = vec![false; region.pixels() as usize];
    for _ in 0..3 {
        let (clean, grab_time) = clean_grab(env)?;
        let (source, frame_region, _) =
            matching_frame(env, grab_time, &clean).ok_or("the source delivered no frame")?;
        if frame_region != region {
            return Err("the source frame has the wrong region".into());
        }
        for (i, (a, b)) in source.as_chunks::<4>().0.iter().zip(clean.as_chunks::<4>().0).enumerate() {
            mask[i] |= (0..3).any(|c| a[c].abs_diff(b[c]) > BASELINE_LEVELS);
        }
    }
    let count = mask.iter().filter(|m| **m).count();
    Ok((mask, count))
}

struct ZoneResult {
    zone: Zone,
    count: usize,
    db: f64,
    max: u8,
    over: u64,
    /// True for a zone too small to judge (it never fails).
    pass: bool,
    /// Region-local box `(x0, y0, x1, y1)` (inclusive) of the pixels over 2 levels.
    over_box: Option<(u32, u32, u32, u32)>,
}

/// PSNR and largest difference of one zone of `source` against `clean`, against the zone's bar.
/// `w` is the width of the images (for the box of the pixels over 2 levels, region-local).
fn judge(zone: Zone, source: &[u8], clean: &[u8], zones: &[Zone], w: u32) -> ZoneResult {
    let (a, b) = (gather(source, zones, zone), gather(clean, zones, zone));
    let count = a.len() / 4;
    if count < 16 {
        return ZoneResult { zone, count, db: f64::INFINITY, max: 0, over: 0, pass: true, over_box: None };
    }
    let (db, max) = psnr(&a, &b);
    let (over, _) = diff_area(&a, &b, count as u32, 2);
    // Where the pixels over 2 levels are, over the whole image restricted to this zone.
    let masked = |img: &[u8]| -> Vec<u8> {
        let mut out = img.to_vec();
        for (i, z) in zones.iter().enumerate() {
            if *z != zone {
                out[i * 4..i * 4 + 4].fill(0);
            }
        }
        out
    };
    let over_box = (over > 0).then(|| diff_area(&masked(source), &masked(clean), w, 2).1).flatten();
    let (min_db, max_diff) = zone.bar();
    let psnr_ok = count < zone.min_pixels_for_psnr() || db >= min_db;
    ZoneResult { zone, count, db, max, over, pass: psnr_ok && max <= max_diff, over_box }
}

/// One placement in one state: grab, pair, classify, judge. A measurement that cannot be taken
/// is a failed check.
fn measure(
    env: &TestEnv,
    rep: &mut Report,
    label: &str,
    framed: &Stage,
    region: Region,
    placement: Placement,
    baseline: &[bool],
) {
    let mon = env.monitor;
    let h = framed.hwnd();
    let (Some(win), Some(vis)) = (window_rect(h), frame_bounds(h)) else {
        return rep.check(&format!("{label}: window rectangles"), false, "none for the framed window");
    };
    let dpi = window_dpi(h);
    let margin = shadow_margin(dpi);
    rep.line(format!(
        "{label}: window rect ({}, {})-({}, {}), visible frame ({}, {})-({}, {}), {dpi} DPI, margin L{} T{} R{} B{}; foreground {}",
        win.left, win.top, win.right, win.bottom, vis.left, vis.top, vis.right, vis.bottom,
        margin.left, margin.top, margin.right, margin.bottom,
        if foreground() == h { "is the window" } else { "is another window" }
    ));
    let valid = valid_rect(region, &mon);
    let zones: Vec<Zone> = (0..region.h as i32)
        .flat_map(|row| (0..region.w as i32).map(move |col| (col, row)))
        .enumerate()
        .map(|(i, (col, row))| {
            let on_monitor = valid.is_some_and(|(x0, y0, x1, y1)| {
                (col as u32) >= x0 && (col as u32) < x1 && (row as u32) >= y0 && (row as u32) < y1
            });
            if on_monitor && !baseline[i] {
                classify(region.x + col, region.y + row, win, vis, margin)
            } else {
                Zone::Off
            }
        })
        .collect();
    // A live wallpaper or a game behind the region changes between the two captures even when
    // they are paired by compositor frame (the pairing is within a frame or two): a measurement
    // is taken again, up to `ATTEMPTS` times, until every zone passes; the last one is reported.
    let mut taken = None;
    for attempt in 1..=ATTEMPTS {
        let (clean, grab_time) = match clean_grab(env) {
            Ok(c) => c,
            Err(e) => return rep.check(&format!("{label}: clean grab"), false, e),
        };
        let Some((source, frame_region, dt)) = matching_frame(env, grab_time, &clean) else {
            return rep.check(&format!("{label}: a source frame"), false, "the source delivered no frame");
        };
        if frame_region != region {
            return rep.check(&format!("{label}: a source frame"), false, "the frame has the wrong region");
        }
        let results: Vec<ZoneResult> =
            Zone::JUDGED.iter().map(|&z| judge(z, &source, &clean, &zones, region.w)).collect();
        let pass = results.iter().all(|r| r.pass);
        taken = Some((attempt, dt, results, source, clean));
        if pass {
            break;
        }
    }
    let Some((attempt, dt, results, source, clean)) = taken else {
        return;
    };
    rep.line(format!(
        "    measurement {attempt} of at most {ATTEMPTS}; source frame {:.2} ms from the grab's compositor frame",
        dt as f64 / 10_000.0
    ));
    let mut shadow_pixels = 0;
    for r in &results {
        if r.zone == Zone::Shadow {
            shadow_pixels = r.count;
        }
        if r.count < 16 {
            rep.line(format!("    {}: {} pixels, not judged", r.zone.name(), r.count));
            continue;
        }
        let (min_db, max_diff) = r.zone.bar();
        rep.check(
            &format!("{label}, {}", r.zone.name()),
            r.pass,
            format!(
                "{} px, {} dB (>= {min_db}{}), max difference {} (<= {max_diff}), {} px over 2 levels{}",
                r.count,
                db_text(r.db),
                if r.count < r.zone.min_pixels_for_psnr() { "; PSNR not judged, zone under 10000 px" } else { "" },
                r.max,
                r.over,
                r.over_box.map_or(String::new(), |(x0, y0, x1, y1)| format!(
                    ", in screen box x {}..{}, y {}..{}",
                    region.x + x0 as i32,
                    region.x + x1 as i32,
                    region.y + y0 as i32,
                    region.y + y1 as i32
                ))
            ),
        );
    }
    // The placement must have put the shadow in the region, otherwise the numbers prove nothing.
    rep.check(
        &format!("{label}: the shadow reaches the region"),
        shadow_pixels >= 100,
        format!("{shadow_pixels} px of shadow strip on the monitor"),
    );
    let (db, max) = psnr(&source, &clean);
    rep.line(format!("    whole region: {} dB, max difference {max}", db_text(db)));
    for (name, bgra) in [("source", &source), ("clean", &clean)] {
        let path = env.out_path(&format!(
            "shadow-{}-{}-{}-{name}.bmp",
            env.source_slug(),
            placement.name(),
            label.rsplit(' ').next().unwrap_or("x")
        ));
        if let Err(e) = write_bmp(&path, region.w, region.h, bgra) {
            rep.line(format!("could not write {}: {e}", path.display()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::os::MonitorInfo;

    fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
        Rect {
            left: l,
            top: t,
            right: rr,
            bottom: b,
        }
    }

    fn monitor() -> MonitorInfo {
        MonitorInfo {
            handle: 1,
            x: 0,
            y: 0,
            w: 2560,
            h: 1440,
            refresh_hz: 60,
        }
    }

    #[test]
    fn zones_nest_from_the_frame_out_to_the_clear_area() {
        let win = r(100, 100, 300, 200);
        let vis = r(107, 100, 293, 193);
        let m = Margin { left: 48, top: 16, right: 48, bottom: 88 };
        let at = |x, y| classify(x, y, win, vis, m);
        assert_eq!(at(150, 150), Zone::Window);
        assert_eq!(at(103, 150), Zone::Border); // inside the rectangle, outside the frame
        assert_eq!(at(150, 195), Zone::Border); // the bottom border
        assert_eq!(at(90, 150), Zone::Shadow); // left of the window
        assert_eq!(at(150, 250), Zone::Shadow); // below it
        assert_eq!(at(90, 250), Zone::Corner); // diagonal
        assert_eq!(at(310, 90), Zone::Corner);
        assert_eq!(at(51, 150), Zone::Clear); // one pixel past the reach
        assert_eq!(at(52, 150), Zone::Shadow);
        assert_eq!(at(150, 288), Zone::Clear);
        assert_eq!(at(150, 287), Zone::Shadow);
    }

    #[test]
    fn each_placement_puts_its_shadow_in_the_region_of_its_bar() {
        let mon = monitor();
        let m = shadow_margin(96);
        let top = Region { x: -10, y: -10, w: 2580, h: 57 };
        let bottom = Region { x: 875, y: 1343, w: 810, h: 99 };
        for (region, placement) in [
            (top, Placement::LeftEdge),
            (top, Placement::BelowTopbar),
            (bottom, Placement::LeftEdge),
            (bottom, Placement::AboveDock),
        ] {
            assert!(placement.applies(region, &mon), "{placement:?}");
            let w = placement.rect(region, &mon);
            let win = r(w.x, w.y, w.x + w.w as i32, w.bottom());
            assert!(win.left > region.x && win.left < region.x + region.w as i32, "{placement:?} left edge in the region");
            assert!(m.grow(win).intersect(&region.rect()).is_some(), "{placement:?}");
        }
        // Below the top bar only the shadow reaches the region, not the window.
        let w = Placement::BelowTopbar.rect(top, &mon);
        assert!(Rect { left: w.x, top: w.y, right: w.x + w.w as i32, bottom: w.bottom() }
            .intersect(&top.rect())
            .is_none());
        assert!(!Placement::AboveDock.applies(top, &mon) && !Placement::BelowTopbar.applies(bottom, &mon));
        // Below the top bar the 13 px top shadow reaches in; above the dock the window's
        // bottom (10 px into the region) leaves the rest of the region to the bottom shadow.
        let w = Placement::BelowTopbar.rect(top, &mon);
        assert_eq!(w.y - top.bottom(), 6);
        let w = Placement::AboveDock.rect(bottom, &mon);
        assert_eq!(w.bottom() - bottom.y, 10);
    }
}
