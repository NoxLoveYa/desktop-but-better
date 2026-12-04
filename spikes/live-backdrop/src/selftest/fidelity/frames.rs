//! Fidelity (the LB1 content gate, built here so every source gets it): the newest frame of
//! the source against a clean monitor grab of the same rectangle. The glass is cloaked, one
//! `DwmFlush` later a new capture session takes the first frame composed after that, and the
//! two are compared: PSNR >= 40 dB and a largest difference of 8 levels (threshold G of
//! `docs/live-backdrop.md`). The stage shows static bars. Both images go to `out/` as BMP.

use dbb_win::backdrop::{capture::LocalRect, BackdropFrame, Region};

use crate::{
    harness::{
        glass::GlassMode,
        os::{dwm_flush, hwnd_from_value, qpc_100ns, set_cloak},
        shared::lock,
    },
    selftest::{
        support::{
            analysis::{crop, diff_area, psnr},
            dump::write_bmp,
        },
        Report, TestEnv,
    },
    sources::snapshot::grab_monitor,
};

const MIN_PSNR_DB: f64 = 40.0;
const MAX_DIFF: u8 = 8;
/// Comparisons taken at most (a live wallpaper can differ between the two captures).
const ATTEMPTS: u32 = 5;

/// The region as the screen shows it without our glass: the glass off the screen, one
/// compositor frame, then a session whose first frame is the desktop as it is now. (A
/// mirror that is uncloaked under the glass is on the screen and in this grab.)
pub fn clean_grab(env: &TestEnv) -> Result<(Vec<u8>, i64), String> {
    clean_grab_rect(env, env.region_local())
}

/// `clean_grab` for any monitor-local rectangle (the shadow reach measurement reads a window and
/// its surroundings, far from the region).
pub fn clean_grab_rect(env: &TestEnv, rect: LocalRect) -> Result<(Vec<u8>, i64), String> {
    let hwnd = hwnd_from_value(env.glass_hwnd);
    set_cloak(hwnd, true).map_err(|e| format!("cannot cloak the glass: {e}"))?;
    dwm_flush();
    let after = qpc_100ns();
    let grabbed = grab_monitor(env.monitor, after);
    let _ = set_cloak(hwnd, false);
    let mut grabbed = grabbed.map_err(|e| format!("clean grab: {e}"))?;
    let time = grabbed.time;
    grabbed
        .read(rect, Vec::new())
        .map(|bgra| (bgra, time))
        .ok_or_else(|| "the clean grab has nothing in the rectangle".to_string())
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
    let near = env.taps.ring.around(time, 2 * env.period_100ns() + env.period_100ns() / 2);
    let best = near
        .into_iter()
        .map(|(dt, bgra)| (psnr(&bgra, clean).0, dt, bgra))
        .max_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, dt, bgra)) = best {
        return Some((bgra, env.layout.region, dt));
    }
    if let Some((bgra, dt)) = env.taps.ring.closest(time) {
        return Some((bgra, env.layout.region, dt));
    }
    let frame = lock(&env.shared.last_frame).clone()?;
    Some((frame.bgra, frame.region, 0))
}

/// Starts the frame ring and lets it fill, so `matching_frame` has frames to choose from.
pub fn prepare(env: &TestEnv) {
    env.taps.ring.start();
    env.sleep(800);
}

pub fn run(env: &TestEnv) -> Report {
    let mut rep = Report::new("fidelity vs a clean monitor grab");
    env.set_mode(GlassMode::PassThrough);
    prepare(env);
    env.registry.check("running");
    // A live wallpaper or a game behind the region can change between the monitor capture and the
    // window capture even when they are paired by compositor frame (the pairing is within a frame
    // or two): the comparison is taken again, up to `ATTEMPTS` times, until it passes.
    let mut taken = None;
    for attempt in 1..=ATTEMPTS {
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
        let (db, max) = psnr(&source, &clean);
        let pass = db >= MIN_PSNR_DB && max <= MAX_DIFF;
        taken = Some((attempt, clean, grab_time, source, region, dt));
        if pass {
            break;
        }
    }
    let Some((attempt, clean, grab_time, source, region, dt)) = taken else {
        return rep.abort("no measurement");
    };
    rep.line(format!(
        "comparison {attempt} of at most {ATTEMPTS}; source frame of region {}x{} ({} px), captured {:.2} ms from the clean grab's compositor frame",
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
    if let Some((x0, y0, x1, y1)) = bbox {
        let bands = differing_bands(frame.bgra(), &clean, w, h);
        let text: Vec<String> = bands.iter().map(|(y, n)| format!("{y}:{n}")).collect();
        rep.line(format!(
            "pixels over {MAX_DIFF} levels per band of 8 region rows (region row: count): {}",
            text.join(" ")
        ));
        // What is left of the region above the first band that differs (the rows a window with a
        // backdrop DWM composes at screen time, like a translucent taskbar, does not reach).
        if let Some(&(first, _)) = bands.first().filter(|(y, _)| *y > 0) {
            let rect = (0, 0, w, first);
            let (db, max) = psnr(&crop(frame.bgra(), w, rect), &crop(&clean, w, rect));
            rep.line(format!("region rows 0..{first}, above the first differing band: PSNR {db:.1} dB, max difference {max}"));
        }
        explain_difference(&mut rep, frame.region, (x0, y0, x1, y1));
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

/// `(first row, count)` for every band of 8 rows that has pixels differing by more than `MAX_DIFF`.
fn differing_bands(a: &[u8], b: &[u8], w: u32, h: u32) -> Vec<(u32, u64)> {
    (0..h.div_ceil(8))
        .filter_map(|band| {
            let (y0, y1) = (band * 8, ((band + 1) * 8).min(h));
            let rect = (0, y0, w, y1);
            let (count, _) = diff_area(&crop(a, w, rect), &crop(b, w, rect), w, MAX_DIFF);
            (count > 0).then_some((y0, count))
        })
        .collect()
}

/// Names the windows that reach the box where the source differs from the screen (region-local
/// `(x0, y0, x1, y1)`), top to bottom, with everything the mirror's filter looks at, and says
/// whether the mirror's window list holds them. The evidence for the rule in
/// `windows_set::skip_reason`.
fn explain_difference(rep: &mut Report, region: Region, (x0, y0, x1, y1): (u32, u32, u32, u32)) {
    use dbb_win::backdrop::{fidelity::WindowFacts, windows_set, Rect};
    let bbox = Rect {
        left: region.x + x0 as i32,
        top: region.y + y0 as i32,
        right: region.x + x1 as i32,
        bottom: region.y + y1 as i32,
    };
    rep.line(format!("windows reaching the box (screen {},{}-{},{}), top to bottom:", bbox.left, bbox.top, bbox.right, bbox.bottom));
    for h in windows_set::top_level_windows() {
        let Some(r) = windows_set::window_rect(h) else { continue };
        // Windows that are not visible draw nothing anywhere: not evidence.
        if r.intersect(&bbox).is_none() || !crate::selftest::support::window_detail::is_visible(h) {
            continue;
        }
        let skip = WindowFacts::read(h)
            .skip_reason()
            .map_or("in the mirror".to_string(), |s| format!("SKIPPED: {}", s.describe()));
        rep.line(format!("    [{skip}] {}", crate::selftest::support::window_detail::describe_detail(h)));
    }
}

/// LB4: the texture the shader samples (the glass's backdrop, filled by the GPU copy from a shared
/// slot) is bit for bit one of the frames the mirror delivered. Those frames are read from the
/// shared slots themselves (`taps.ring`), so the chain from the capture frame to the glass is covered end to end.
fn gpu_chain(env: &TestEnv, rep: &mut Report) {
    for attempt in 1..=6 {
        *lock(&env.shared.backdrop_copy) = None;
        env.shared.readback.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = env.proxy.send_event(crate::harness::shared::UserEvent::Redraw);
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
        if let Some(t) = env.taps.ring.find_equal(&copy) {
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
