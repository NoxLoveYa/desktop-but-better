//! Fidelity (the LB1 content gate, built here so every source gets it): the newest frame of
//! the source against a clean monitor grab of the same rectangle. The glass is cloaked, one
//! `DwmFlush` later a new capture session takes the first frame composed after that, and the
//! two are compared: PSNR >= 40 dB and a largest difference of 8 levels (threshold G of
//! `docs/live-backdrop.md`). The stage shows static bars. Both images go to `out/` as BMP.

use super::{
    analysis::{diff_area, psnr},
    dump::write_bmp,
    Report, TestEnv,
};
use crate::{
    glass::GlassMode,
    shared::lock,
    snapshot::grab_monitor,
    sys::win::{dwm_flush, hwnd_from_value, qpc_100ns, set_cloak},
};

const MIN_PSNR_DB: f64 = 40.0;
const MAX_DIFF: u8 = 8;

/// The region as the screen shows it without our glass: the glass off the screen, one
/// compositor frame, then a session whose first frame is the desktop as it is now. (A
/// mirror that is uncloaked under the glass is on the screen and in this grab.)
pub fn clean_grab(env: &TestEnv) -> Result<Vec<u8>, String> {
    let hwnd = hwnd_from_value(env.glass_hwnd);
    set_cloak(hwnd, true).map_err(|e| format!("cannot cloak the glass: {e}"))?;
    dwm_flush();
    let after = qpc_100ns();
    let grabbed = grab_monitor(env.monitor, after);
    let _ = set_cloak(hwnd, false);
    let mut grabbed = grabbed.map_err(|e| format!("clean grab: {e}"))?;
    grabbed
        .read(env.region_local(), Vec::new())
        .ok_or_else(|| "the clean grab has nothing in the region".to_string())
}

pub fn run(env: &TestEnv) -> Report {
    let mut rep = Report::new("fidelity vs a clean monitor grab");
    env.set_mode(GlassMode::PassThrough);
    env.sleep(800);
    env.registry.check("running");
    let Some(frame) = lock(&env.shared.last_frame).clone() else {
        return rep.abort("the source delivered no frame");
    };
    if frame.region != env.layout.region {
        return rep.abort("the source frame has the wrong region");
    }
    rep.line(format!(
        "source frame #{} of region {}x{} ({} px)",
        frame.seq,
        frame.region.w,
        frame.region.h,
        frame.region.pixels()
    ));

    let clean = match clean_grab(env) {
        Ok(c) => c,
        Err(e) => return rep.abort(e),
    };
    let (w, h) = (frame.region.w, frame.region.h);
    let (db, max) = psnr(&frame.bgra, &clean);
    rep.check(
        "PSNR >= 40 dB and max difference <= 8 levels",
        db >= MIN_PSNR_DB && max <= MAX_DIFF,
        format!("{db:.1} dB, max difference {max}"),
    );
    let (count, bbox) = diff_area(&frame.bgra, &clean, w, MAX_DIFF);
    match bbox {
        Some((x0, y0, x1, y1)) => rep.line(format!(
            "{count} pixels differ by more than {MAX_DIFF} levels, inside region-local box x {x0}..{x1}, y {y0}..{y1} (screen x {}..{}, y {}..{})",
            frame.region.x + x0 as i32,
            frame.region.x + x1 as i32,
            frame.region.y + y0 as i32,
            frame.region.y + y1 as i32
        )),
        None => rep.line(format!("no pixel differs by more than {MAX_DIFF} levels")),
    }
    for (name, bgra) in [("source", &frame.bgra), ("clean", &clean)] {
        let path = env.out_path(&format!("fidelity-{}-{name}.bmp", env.source_slug()));
        match write_bmp(&path, w, h, bgra) {
            Ok(()) => rep.line(format!("picture: {}", path.display())),
            Err(e) => rep.line(format!("could not write {}: {e}", path.display())),
        }
    }
    rep
}
