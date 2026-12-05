//! The judgement of the pooled events and the idle and cost checks of the animation acceptance.

use super::*;

/// Whether DWM's animation of the event changes the window's opacity (the "no pop-in" rule is about
/// those): minimise, restore, maximise and restore-down move or scale an opaque window.
pub(super) fn fades(event: Event) -> bool {
    matches!(event, Event::Open | Event::Hide | Event::Close)
}

/// The part of a framed window's chain the test is about, in the order the tables list them.
pub(super) fn events_of(wanted: Option<&Vec<String>>) -> Vec<Event> {
    let all = [
        Event::Open,
        Event::Hide,
        Event::Minimize,
        Event::Restore,
        Event::Maximize,
        Event::RestoreDown,
        Event::Close,
    ];
    match wanted {
        None => all.to_vec(),
        Some(names) => all.into_iter().filter(|e| names.iter().any(|n| n == e.name())).collect(),
    }
}

pub(super) fn write_csv(rig: &Rig, event: Event, kind: WindowKind, pooled: &Pooled) {
    let mut text = String::from("run,t_ms,offset,raw_psnr,raw_max,blur_psnr,blur_max,strict_blur_psnr,strict_blur_max,pop\n");
    for (run, s) in &pooled.frames {
        let _ = writeln!(
            text,
            "{run},{:.2},{},{:.2},{},{:.2},{:.2},{:.2},{:.2},{}",
            s.t_ms,
            s.offset,
            s.raw_psnr.min(999.0),
            s.raw_max,
            s.blur_psnr.min(999.0),
            s.blur_max,
            s.strict_blur_psnr.min(999.0),
            s.strict_blur_max,
            s.pop.map_or(String::new(), |p| format!("{p:.3}")),
        );
    }
    let path = rig.env.out_path(&format!("anim-synth-{}-{}.csv", event.name(), kind.name()));
    if let Err(e) = fs::write(&path, text) {
        println!("could not write {}: {e}", path.display());
    }
}

pub(super) fn series(frames: &[(usize, FrameStat)], f: impl Fn(&FrameStat) -> f64) -> Vec<f64> {
    frames.iter().map(|(_, s)| f(s)).collect()
}

pub(super) fn range_text(v: &[f64], db: bool) -> String {
    match min_median_max(v) {
        Some((lo, mid, hi)) if db => format!("{} / {} / {} dB", db_text(lo), db_text(mid), db_text(hi)),
        Some((lo, mid, hi)) => format!("{lo:.1} / {mid:.1} / {hi:.1}"),
        None => "no frames".to_string(),
    }
}

/// The checks and the lines of one (kind, event).
pub(super) fn judge(rep: &mut Report, rig: &Rig, kind: WindowKind, event: Event, pooled: &Pooled) {
    let started = pooled.started;
    let label = format!("{} {}", kind.name(), event.name());
    let animated = kind_is_animated(kind.name());
    let frames = &pooled.frames;
    let per_run = pooled.per_run.iter().sum::<usize>() as f64 / pooled.runs.max(1) as f64;
    let offsets = |o: i32| frames.iter().filter(|(_, s)| s.offset == o).count();
    let start = min_median_max(&pooled.start_frames);
    rep.line(format!(
        "{label}: {} runs, {per_run:.1} mirror frames per run; paired offset -1/0/+1 frames: {}/{}/{}; first mirror frame {} the first screen frame (median {} frames)",
        pooled.runs,
        offsets(-1),
        offsets(0),
        offsets(1),
        if start.is_some_and(|s| s.1 > 0.0) { "after" } else { "before or with" },
        start.map_or("?".to_string(), |s| format!("{:+.1}", s.1)),
    ));
    rep.line(format!(
        "    raw PSNR min/median/max {}; raw max difference {} (worst {})",
        range_text(&series(frames, |s| s.raw_psnr), true),
        range_text(&series(frames, |s| f64::from(s.raw_max)), false),
        frames.iter().map(|(_, s)| s.raw_max).max().unwrap_or(0),
    ));
    rep.line(format!(
        "    blurred (sigma {}) PSNR min/median/max {}; max difference min/median/max {} levels",
        rig.sigma,
        range_text(&series(frames, |s| s.blur_psnr), true),
        range_text(&series(frames, |s| f64::from(s.blur_max)), false),
    ));
    rep.line(format!(
        "    strict pairing (the frame's own time, no tolerance): blurred PSNR {}; max difference {} levels",
        range_text(&series(frames, |s| s.strict_blur_psnr), true),
        range_text(&series(frames, |s| f64::from(s.strict_blur_max)), false),
    ));
    let pops: Vec<f32> = frames.iter().filter_map(|(_, s)| s.pop).collect();
    let worst_pop = pops.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    if animated && fades(event) {
        rep.line(format!(
            "    pop probe found in {} of {} runs; the window is at most {} more opaque in the mirror than on the screen",
            pooled.probes,
            pooled.runs,
            if pops.is_empty() { "?".to_string() } else { format!("{worst_pop:.2}") },
        ));
    }
    if let Some(w) = &pooled.worst {
        let (width, height) = (rig.region.w, rig.region.h);
        for (name, img) in [("mirror", &w.mirror), ("screen", &w.screen)] {
            let path = rig.env.out_path(&format!("anim-synth-{}-{}-worst-{name}.bmp", event.name(), kind.name()));
            if let Err(e) = write_bmp(&path, width, height, img) {
                rep.line(format!("could not write {}: {e}", path.display()));
            }
        }
        rep.line(format!(
            "    worst frame: blurred max {:.1} levels at {:.1} ms in run {} (out/anim-synth-{}-{}-worst-*.bmp)",
            w.max, w.t_ms, w.run, event.name(), kind.name()
        ));
    }
    if let Some((r, slope)) = correlation(&pooled.phase_half) {
        rep.line(format!(
            "    DWM's start against the frame cycle: half-way time of the screen's change vs the call's phase in the compositor frame over {} runs: correlation {r:+.2}, slope {slope:+.2} ms per ms of phase; half-way time min/median/max {}",
            pooled.phase_half.len(),
            range_text(&pooled.phase_half.iter().map(|p| p.1).collect::<Vec<_>>(), false),
        ));
    }
    if animated && plays(rig.env) {
        for line in landing::lines(&pooled.landing, rig.env.period_ms()) {
            rep.line(line);
        }
    }
    write_csv(rig, event, kind, pooled);

    rep.check(
        &format!("{label}: frames to judge"),
        per_run >= 3.0 || !animated && pooled.runs > 0,
        format!("{per_run:.1} mirror frames per run in -50..400 ms"),
    );
    if animated {
        let psnr: Vec<f64> = series(frames, |s| s.blur_psnr);
        let (lo, mid, _) = min_median_max(&psnr).unwrap_or((0.0, 0.0, 0.0));
        let worst = frames.iter().map(|(_, s)| s.blur_max).fold(0.0f32, f32::max);
        rep.check(
            &format!("{label}: every frame blurred max difference <= {MAX_LEVELS} levels"),
            !frames.is_empty() && worst <= MAX_LEVELS,
            format!("worst {worst:.1} levels over {} frames", frames.len()),
        );
        rep.check(
            &format!("{label}: every frame blurred >= {MIN_DB} dB, median >= {MEDIAN_DB} dB"),
            !frames.is_empty() && lo >= MIN_DB && mid >= MEDIAN_DB,
            format!("min {} dB, median {} dB", db_text(lo), db_text(mid)),
        );
        if fades(event) {
            rep.check(
                &format!("{label}: no pop-in (never more than {MAX_POP} more opaque than the screen)"),
                pooled.probes > 0 && worst_pop <= MAX_POP,
                if pooled.probes == 0 { "no pixel the window covers solidly: nothing to measure".to_string() } else { format!("worst {worst_pop:.2}") },
            );
        }
        let want = if plays(rig.env) { pooled.runs as u64 } else { 0 };
        rep.check(
            &format!("{label}: the tracker played {} animations", if plays(rig.env) { "one per run" } else { "none (--anim off)" }),
            started == want,
            format!("{started} started for {} runs", pooled.runs),
        );
    } else {
        let worst = frames.iter().map(|(_, s)| s.raw_max).max().unwrap_or(0);
        rep.check(
            &format!("{label}: unanimated and exact (every frame within {EXACT_LEVELS} levels of the screen)"),
            !frames.is_empty() && worst <= EXACT_LEVELS,
            format!("worst raw difference {worst} over {} frames", frames.len()),
        );
        rep.check(
            &format!("{label}: no animation started for a window DWM does not animate"),
            started == 0,
            format!("{started} started"),
        );
    }
}

/// The idle and cost checks: the clock parks, the settings are read on `WM_SETTINGCHANGE` only, N open and
/// close cycles cost little CPU and leak no thumbnail.
pub(super) fn cost_checks(rep: &mut Report, rig: &Rig) {
    let env = rig.env;
    let stats = &rig.tracker.stats;
    let Some(clock) = lock(&rig.tracker.clock).clone() else {
        rep.check("the animation clock exists", false, "the tracker has no clock");
        return;
    };
    let calibration = Calibration::cached();
    let ms = |cycles: u64| calibration.map_or(f64::NAN, |c| c.ms(cycles));

    // Idle: nothing opens, hides or closes.
    env.sleep(500);
    let (wakeups, ticks, frames, handled) = (
        clock.wakeups.load(Relaxed),
        clock.ticks.load(Relaxed),
        env.counters.os_frames(),
        stats.ticks.load(Relaxed),
    );
    env.sleep(3000);
    let idle = (
        clock.wakeups.load(Relaxed) - wakeups,
        clock.ticks.load(Relaxed) - ticks,
        env.counters.os_frames() - frames,
        stats.ticks.load(Relaxed) - handled,
    );
    rep.check(
        "idle: the clock does not wake (no animation, 3 s)",
        idle.0 == 0 && idle.1 == 0 && idle.3 == 0,
        format!("{} wake-ups, {} ticks posted, {} handled", idle.0, idle.1, idle.3),
    );
    rep.check(
        "idle: no mirror frame (nothing under the region changes, 3 s)",
        idle.2 == 0,
        format!("{} frames (a window under the region that keeps updating shows here: run with --thumb-only ours)", idle.2),
    );

    // The settings are read when a window of ours gets WM_SETTINGCHANGE for one of them, nothing else.
    let before = anim_settings::reads();
    unsafe {
        SendMessageW(hwnd_from_value(rig.mirror), WM_SETTINGCHANGE, Some(windows::Win32::Foundation::WPARAM(0)), None)
    };
    let after_unrelated = anim_settings::reads();
    unsafe {
        SendMessageW(
            hwnd_from_value(rig.mirror),
            WM_SETTINGCHANGE,
            Some(windows::Win32::Foundation::WPARAM(anim_settings::SPI_SETANIMATION)),
            None,
        )
    };
    let after_animation = anim_settings::reads();
    rep.check(
        "settings: read again on WM_SETTINGCHANGE for SPI_SETANIMATION only",
        after_unrelated == before && after_animation == before + 1,
        format!(
            "reads {before} -> {after_unrelated} (another setting) -> {after_animation} (SPI_SETANIMATION); now {}",
            AnimationSettings::read().describe()
        ),
    );

    // N cycles of a framed window opening and closing.
    let cycles = env.args.anim.cycles;
    if cycles == 0 {
        return;
    }
    let (thumbs_before, counts_before) = (stats.thumbs.load(Relaxed), rig.counts());
    let (busy, wall, tick_ns, clock_cycles, handled_before) = (
        stats.busy_cycles.load(Relaxed),
        stats.busy_ns.load(Relaxed),
        stats.tick_ns.load(Relaxed),
        clock.cycles.load(Relaxed),
        stats.ticks.load(Relaxed),
    );
    let (clock_ticks, fallback) = (clock.clock_ticks.load(Relaxed), clock.fallback_ticks.load(Relaxed));
    let mut failed = None;
    for _ in 0..cycles {
        match rig.window(WindowKind::Framed) {
            Ok(actor) => {
                env.sleep(120);
                let ok = actor.exec(Action::Show).is_ok();
                env.sleep(450);
                let ok = ok && actor.exec(Action::Destroy).is_ok();
                env.sleep(350);
                rig.release(&actor);
                if !ok {
                    failed = Some("a window call failed".to_string());
                    break;
                }
            }
            Err(e) => {
                failed = Some(e);
                break;
            }
        }
    }
    env.sleep(400);
    if let Some(e) = failed {
        rep.check("cost: open and close cycles", false, e);
        return;
    }
    let counts = rig.counts();
    // A close shows as a hide that the destroy turns into a close: count both kinds.
    let played = counts.iter().sum::<u64>() - counts_before.iter().sum::<u64>();
    let per = |v: f64| v / played.max(1) as f64;
    let tracker_ms = ms(stats.busy_cycles.load(Relaxed) - busy);
    let clock_ms = ms(clock.cycles.load(Relaxed) - clock_cycles);
    rep.line(format!(
        "{cycles} open/close cycles: {} opens, {} hides or closes played; tracker thread {tracker_ms:.1} ms CPU ({:.1} ms wall in the handler, {} ticks handled in {:.1} ms), clock thread {clock_ms:.1} ms CPU; clock ticks {} from the compositor clock, {} from the timeout fallback",
        counts[0] - counts_before[0],
        (counts[1] - counts_before[1]) + (counts[2] - counts_before[2]),
        (stats.busy_ns.load(Relaxed) - wall) as f64 / 1e6,
        stats.ticks.load(Relaxed) - handled_before,
        (stats.tick_ns.load(Relaxed) - tick_ns) as f64 / 1e6,
        clock.clock_ticks.load(Relaxed) - clock_ticks,
        clock.fallback_ticks.load(Relaxed) - fallback,
    ));
    let enabled = plays(env);
    rep.check(
        "cost: the tracker plays an animation per open and per close",
        played == if enabled { u64::from(cycles) * 2 } else { 0 },
        format!("{played} played for {cycles} cycles (2 each)"),
    );
    if enabled {
        // Reported, not judged: the design note's target (1 ms per animation) is for a release build; a
        // debug build runs the same code ten times slower.
        for (who, v) in [("tracker", per(tracker_ms)), ("clock", per(clock_ms))] {
            rep.line(format!(
                "cost: {who} CPU per animation {v:.2} ms (debug build; target {COST_TARGET_MS} ms: {})",
                if v <= COST_TARGET_MS { "met" } else { "not met" }
            ));
        }
    }
    let thumbs_after = stats.thumbs.load(Relaxed);
    rep.check(
        "cost: no thumbnail leaks (the registered count is back where it was)",
        thumbs_after == thumbs_before,
        format!("{thumbs_before} before, {thumbs_after} after {cycles} cycles"),
    );
    let wakeups = clock.wakeups.load(Relaxed);
    env.sleep(500);
    rep.check(
        "cost: the clock is parked again after the last animation",
        clock.wakeups.load(Relaxed) == wakeups,
        format!("{} wake-ups in 0.5 s", clock.wakeups.load(Relaxed) - wakeups),
    );
}
