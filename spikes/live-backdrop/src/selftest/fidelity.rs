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
    layout::Region,
    shared::lock,
    snapshot::grab_monitor,
    source::BackdropFrame,
    sys::win::{dwm_flush, hwnd_from_value, qpc_100ns, set_cloak},
};

const MIN_PSNR_DB: f64 = 40.0;
const MAX_DIFF: u8 = 8;

/// The region as the screen shows it without our glass: the glass off the screen, one
/// compositor frame, then a session whose first frame is the desktop as it is now. (A
/// mirror that is uncloaked under the glass is on the screen and in this grab.)
pub fn clean_grab(env: &TestEnv) -> Result<(Vec<u8>, i64), String> {
    let hwnd = hwnd_from_value(env.glass_hwnd);
    set_cloak(hwnd, true).map_err(|e| format!("cannot cloak the glass: {e}"))?;
    dwm_flush();
    let after = qpc_100ns();
    let grabbed = grab_monitor(env.monitor, after);
    let _ = set_cloak(hwnd, false);
    let mut grabbed = grabbed.map_err(|e| format!("clean grab: {e}"))?;
    let time = grabbed.time;
    grabbed
        .read(env.region_local(), Vec::new())
        .map(|bgra| (bgra, time))
        .ok_or_else(|| "the clean grab has nothing in the region".to_string())
}

/// The source's frame to hold against a clean grab composed at `time`. A source that feeds
/// the frame ring (the mirrors) gives the frame of the same compositor frame, so live content
/// behind the glass (a game, a video, an animated wallpaper) does not count as a difference;
/// the others give the newest frame the glass took. Also returns how far its capture time is
/// from `time` (100 ns, 0 for the newest frame) and its region.
pub fn matching_frame(env: &TestEnv, time: i64, clean: &[u8]) -> Option<(Vec<u8>, Region, i64)> {
    // The window capture and the monitor capture stamp the same compositor frame within a
    // frame or two of each other: of the mirror frames within two frame periods of the grab,
    // take the one that is closest to it in content (the offset is printed).
    let near = env.counters.ring.around(time, 2 * env.period_100ns() + env.period_100ns() / 2);
    let best = near
        .into_iter()
        .map(|(dt, bgra)| (psnr(&bgra, clean).0, dt, bgra))
        .max_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, dt, bgra)) = best {
        return Some((bgra, env.layout.region, dt));
    }
    if let Some((bgra, dt)) = env.counters.ring.closest(time) {
        return Some((bgra, env.layout.region, dt));
    }
    let frame = lock(&env.shared.last_frame).clone()?;
    Some((frame.bgra, frame.region, 0))
}

/// Starts the frame ring and lets it fill, so `matching_frame` has frames to choose from.
pub fn prepare(env: &TestEnv) {
    env.counters.ring.start();
    env.sleep(800);
}

pub fn run(env: &TestEnv) -> Report {
    let mut rep = Report::new("fidelity vs a clean monitor grab");
    env.set_mode(GlassMode::PassThrough);
    prepare(env);
    env.registry.check("running");
    let (clean, grab_time) = match clean_grab(env) {
        Ok(c) => c,
        Err(e) => return rep.abort(e),
    };
    let Some((source, region, dt)) = matching_frame(env, grab_time, &clean) else {
        return rep.abort("the source delivered no frame");
    };
    if region != env.layout.region {
        return rep.abort("the source frame has the wrong region");
    }
    rep.line(format!(
        "source frame of region {}x{} ({} px), captured {:.2} ms from the clean grab's compositor frame",
        region.w,
        region.h,
        region.pixels(),
        dt as f64 / 10_000.0
    ));
    let frame = BackdropFrame::new(region, source, grab_time + dt, 0);
    let (w, h) = (frame.region.w, frame.region.h);
    let (db, max) = psnr(frame.bgra(), &clean);
    rep.check(
        "PSNR >= 40 dB and max difference <= 8 levels",
        db >= MIN_PSNR_DB && max <= MAX_DIFF,
        format!("{db:.1} dB, max difference {max}"),
    );
    let (count, bbox) = diff_area(frame.bgra(), &clean, w, MAX_DIFF);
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
    for (name, bgra) in [("source", frame.bgra()), ("clean", &clean)] {
        let path = env.out_path(&format!("fidelity-{}-{name}.bmp", env.source_slug()));
        match write_bmp(&path, w, h, bgra) {
            Ok(()) => rep.line(format!("picture: {}", path.display())),
            Err(e) => rep.line(format!("could not write {}: {e}", path.display())),
        }
    }
    if env.args.gpu_path && env.source_name == "mirror-thumbs" {
        gpu_chain(env, &mut rep);
    }
    rep
}

/// LB4: the texture the shader samples (the glass's backdrop, filled by the GPU copy from a shared
/// slot) is bit for bit one of the frames the mirror delivered. Those frames are read from the
/// shared slots themselves (`counters.ring`), so with `LB_VERIFY_GPU=1` (slot against the CPU
/// reference) the chain from the capture frame to the glass is covered end to end.
fn gpu_chain(env: &TestEnv, rep: &mut Report) {
    for attempt in 1..=6 {
        *lock(&env.shared.backdrop_copy) = None;
        env.shared.readback.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = env.proxy.send_event(crate::shared::UserEvent::Redraw);
        let mut copy = None;
        for _ in 0..200 {
            copy = lock(&env.shared.backdrop_copy).take();
            if copy.is_some() {
                break;
            }
            env.sleep(10);
        }
        let Some(copy) = copy else {
            rep.check("GPU chain: glass backdrop readback", false, "the glass did not answer in 2 s");
            return;
        };
        if let Some(t) = env.counters.ring.find_equal(&copy) {
            rep.check(
                "GPU chain: the glass's backdrop texture equals a shared-slot frame, pixel for pixel",
                true,
                format!("matched a frame captured at {t} (attempt {attempt})"),
            );
            return;
        }
        // The newest frame can be in the glass before the handler has put it in the ring.
        env.sleep(30);
    }
    rep.check(
        "GPU chain: the glass's backdrop texture equals a shared-slot frame, pixel for pixel",
        false,
        "no kept frame matched after 6 attempts",
    );
}
