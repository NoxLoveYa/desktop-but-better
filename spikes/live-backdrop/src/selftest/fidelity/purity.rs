//! A6: purity. The glass is drawn solid magenta while the stage animates; the source must
//! never contain a magenta pixel that was not there before the glass was shown (our own glass
//! in the backdrop would be the feedback loop the whole design avoids).
//!
//! The UI thread counts magenta pixels in every frame the source delivers (`Shared::purity`);
//! the first frame, taken while the glass is still hidden, sets the baseline (a wallpaper may
//! have a few magenta pixels of its own). The frame watcher confirms the magenta glass really
//! was on the screen (probe B), otherwise the check proves nothing.

use std::{fmt::Write as _, fs, time::Duration};

use crate::{
    harness::shared::lock,
    selftest::{
        support::{analysis::magenta_frames, watch::Watcher},
        Report, TestEnv,
    },
    stage::Script,
};

pub fn run(env: &TestEnv) -> Report {
    let mut rep = Report::new("A6 purity");
    let Some(stage) = env.stage.as_ref() else {
        return rep.abort("no stage window");
    };
    let secs = env.args.secs.unwrap_or(30);
    let probes = vec![env.probe_local(env.probes.b)];
    let watcher = match Watcher::start(env.monitor, probes) {
        Ok(w) => w,
        Err(e) => return rep.abort(format!("frame watcher: {e}")),
    };
    rep.line(format!(
        "glass drawn solid magenta, stage animating for {secs} s; source {}",
        env.source_name
    ));
    env.sleep(500);
    env.registry.check("running");
    stage.run(Script::AnimFor(Duration::from_secs(secs)));
    env.sleep(500);
    let frames = watcher.finish();

    let (seen, total) = magenta_frames(&frames, 0);
    rep.check(
        "control: the magenta glass was on the screen",
        total > 0 && seen > 0 && seen * 100 >= total * 80,
        format!("magenta at probe B in {seen} of {total} watcher frames"),
    );

    let purity = lock(&env.shared.purity);
    let baseline = purity.baseline.unwrap_or(0);
    rep.line(format!(
        "source frames checked {}; baseline magenta pixels in the first frame (glass hidden): {}",
        purity.frames, baseline
    ));
    if purity.frames <= 1 {
        rep.line("  note: the source delivered at most one frame, so there is little to check; a static source is pure by construction (the leaky control `--source monitor` shows the check can fail)");
    }
    rep.check(
        "no frame has more magenta than the baseline",
        purity.baseline.is_some() && purity.frames_over == 0,
        format!(
            "{} of {} frames over, worst frame {} extra pixels",
            purity.frames_over, purity.frames, purity.max_extra
        ),
    );

    let mut csv = String::from("seq,capture_ms,magenta_pixels\n");
    let t0 = purity.log.first().map_or(0, |e| e.1);
    for (seq, time, count) in &purity.log {
        let _ = writeln!(csv, "{seq},{:.2},{count}", (time - t0) as f64 / 10_000.0);
    }
    drop(purity);
    let path = env.out_path(&format!("purity-{}.csv", env.source_slug()));
    match fs::write(&path, csv) {
        Ok(()) => rep.line(format!("magenta count per frame: {}", path.display())),
        Err(e) => rep.line(format!("could not write {}: {e}", path.display())),
    }
    rep
}
