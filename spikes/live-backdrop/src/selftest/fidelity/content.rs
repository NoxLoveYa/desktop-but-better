//! LB1 gate 1, content: does the mirror's source frame hold a picture of what is behind the
//! glass, or a fallback fill (black, transparent, a flat colour)?
//!
//! The stage shows static bars under the glass. The source's newest frame and a clean
//! monitor grab (what the screen shows) are cut to the part of the region the stage covers
//! and compared:
//!
//! * the source frame there is not uniform: luma standard deviation > 2 levels;
//! * the grab there is not uniform either (control: the stage really is on screen);
//! * the source's pixel at probe B is within 8 levels of the grab's.
//!
//! Both images go to `out/` as BMP. PSNR and the box of differing pixels are printed (the
//! fidelity gate proper is `--test fidelity`).

use dbb_win::backdrop::BackdropFrame;

use super::frames::{clean_grab, matching_frame, prepare};
use crate::{
    harness::{glass::GlassMode, layout::stage_rect},
    selftest::{
        support::{
            analysis::{crop, diff_area, frame_stats, psnr},
            dump::write_bmp,
        },
        Report, TestEnv,
    },
};

const MIN_STD: f64 = 2.0;
const MAX_DIFF: u8 = 8;

pub fn run(env: &TestEnv) -> Report {
    let mut rep = Report::new("LB1 gate 1: content");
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
        "source frame captured {:.2} ms from the clean grab's compositor frame",
        dt as f64 / 10_000.0
    ));
    let frame = BackdropFrame::new(region, source, grab_time + dt, 0);
    let (w, h) = (region.w, region.h);

    // The part of the region the stage covers, in region-local pixels.
    let stage = stage_rect(&env.probes, &env.monitor);
    let x0 = (stage.x - region.x).clamp(0, w as i32) as u32;
    let y0 = (stage.y - region.y).clamp(0, h as i32) as u32;
    let x1 = (stage.x + stage.w as i32 - region.x).clamp(0, w as i32) as u32;
    let y1 = (stage.y + stage.h as i32 - region.y).clamp(0, h as i32) as u32;
    if x1 <= x0 || y1 <= y0 {
        return rep.abort("the stage does not overlap the region");
    }
    let rect = (x0, y0, x1, y1);
    rep.line(format!(
        "source frame #{} {}x{}; stage covers region-local x {x0}..{x1}, y {y0}..{y1}",
        frame.seq, w, h
    ));
    let src_stage = frame_stats(&crop(frame.bgra(), w, rect));
    let clean_stage = frame_stats(&crop(&clean, w, rect));
    rep.line(format!(
        "source over the stage: luma mean {:.1} std {:.2}, first pixel rgb {:?}; screen over the stage: luma mean {:.1} std {:.2}, first pixel rgb {:?}",
        src_stage.luma_mean,
        src_stage.luma_std,
        src_stage.first_rgb,
        clean_stage.luma_mean,
        clean_stage.luma_std,
        clean_stage.first_rgb
    ));
    rep.check(
        "control: the screen shows the stage (luma std > 2)",
        clean_stage.luma_std > MIN_STD,
        format!("std {:.2}", clean_stage.luma_std),
    );
    rep.check(
        "source frame is a picture, not a fill (luma std > 2 over the stage)",
        src_stage.luma_std > MIN_STD,
        format!("std {:.2}", src_stage.luma_std),
    );

    // Probe B in region-local pixels.
    let bx = (env.probes.b.0 - region.x).clamp(0, w as i32 - 1) as usize;
    let by = (env.probes.b.1 - region.y).clamp(0, h as i32 - 1) as usize;
    let at = |img: &[u8]| {
        let i = (by * w as usize + bx) * 4;
        [img[i + 2], img[i + 1], img[i]]
    };
    let (s, c) = (at(frame.bgra()), at(&clean));
    let close = (0..3).all(|k| s[k].abs_diff(c[k]) <= MAX_DIFF);
    rep.check(
        "source pixel at probe B matches the screen (within 8 levels)",
        close,
        format!("source rgb {s:?}, screen rgb {c:?}"),
    );

    let (db, max) = psnr(frame.bgra(), &clean);
    let (count, bbox) = diff_area(frame.bgra(), &clean, w, MAX_DIFF);
    rep.line(format!(
        "whole region vs screen: PSNR {db:.1} dB, max difference {max}, {count} pixels differ by more than {MAX_DIFF}{}",
        bbox.map_or(String::new(), |(a, b, c, d)| format!(" (box x {a}..{c}, y {b}..{d})"))
    ));
    for (name, bgra) in [("source", frame.bgra()), ("clean", &clean)] {
        let path = env.out_path(&format!("content-{}-{name}.bmp", env.source_slug()));
        match write_bmp(&path, w, h, bgra) {
            Ok(()) => rep.line(format!("picture: {}", path.display())),
            Err(e) => rep.line(format!("could not write {}: {e}", path.display())),
        }
    }
    rep
}
