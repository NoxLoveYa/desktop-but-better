//! LB2 gate, popups: a context menu and a tooltip of the stage window, opened by script over
//! the probe column (spanning probe A on the real screen and probe B inside the glass), must
//! appear in the source within 3 frames of appearing on the screen, and leave it just as fast.
//!
//! Three variants, because of where a popup lands in the z-order:
//!
//! * `menu (above the glass, glass re-raised)`: a real `#32768` menu. Menus and tooltips are
//!   topmost windows, so a new one opens above the glass and is, correctly, not behind it. The
//!   shell of the product keeps the bar above them by raising it again; the test driver stands in
//!   for that: it sends the glass a re-raise as soon as the popup shows at A. The lag therefore
//!   includes one UI-thread hop and the `SetWindowPos` calls of the re-raise.
//! * `tooltip (above the glass, glass re-raised)`: the same with a plain tooltip-style window.
//! * `tooltip (opened below the glass)`: the window is shown right below the stage, so below the
//!   mirror: no re-raise, the cost of the show event alone.
//!
//! A (watcher) is the real screen; B is read from the source's own frames (the probe log).
//! A popup "shows" when its colour differs from the stage colour by more than 60 summed levels.

use std::{fmt::Write as _, fs, time::Duration};

use crate::{
    harness::{os::qpc_100ns, shared::UserEvent},
    selftest::{
        support::{
            analysis::{first_back, first_differing, frames_of, percentile},
            watch::Watcher,
        },
        Report, TestEnv,
    },
    stage::{palette, Popup, PopupSpec},
};

const THRESHOLD: i32 = 60;
const REPS: usize = 5;
const HOLD: Duration = Duration::from_millis(600);

#[derive(Clone, Copy)]
struct Variant {
    name: &'static str,
    kind: Popup,
    raise: bool,
    below: bool,
}

const VARIANTS: [Variant; 3] = [
    Variant {
        name: "menu (above the glass, glass re-raised)",
        kind: Popup::Menu,
        raise: true,
        below: false,
    },
    Variant {
        name: "tooltip (above the glass, glass re-raised)",
        kind: Popup::Tooltip,
        raise: true,
        below: false,
    },
    Variant {
        name: "tooltip (opened below the glass)",
        kind: Popup::Tooltip,
        raise: false,
        below: true,
    },
];

pub fn run(env: &TestEnv) -> Report {
    let mut rep = Report::new("LB2 gate: popups (menu and tooltip of the stage window)");
    let Some(stage) = env.stage.as_ref() else {
        return rep.abort("no stage window");
    };
    let region = env.layout.region;
    let (a, b) = (env.probes.a, env.probes.b);
    let local = (
        (b.0 - region.x).clamp(0, region.w as i32 - 1) as u32,
        (b.1 - region.y).clamp(0, region.h as i32 - 1) as u32,
    );
    let watcher = match Watcher::start(env.monitor, vec![env.probe_local(a)]) {
        Ok(w) => w,
        Err(e) => return rep.abort(format!("frame watcher: {e}")),
    };
    env.taps.probe.start(vec![local]);
    env.sleep(600);
    env.registry.check("running");

    // The popup covers both probes: from 20 px above the higher one to 40 px below the lower.
    let y0 = (a.1.min(b.1) - 20).max(env.monitor.y);
    let y1 = a.1.max(b.1) + 40;
    let spec = PopupSpec {
        x: a.0 - 60,
        y: y0,
        w: 120,
        h: y1 - y0,
        hold: HOLD,
        below: None,
    };
    let mirror = env.registry.find("mirror");
    if mirror.is_none() {
        return rep.abort("no mirror window registered (use --source mirror-thumbs)");
    }
    rep.line(format!(
        "popup rect ({}, {}) {}x{}; refresh {} Hz; probe A {a:?} (screen), B region-local {local:?} (source); stage colour {:?}",
        spec.x, spec.y, spec.w, spec.h, env.monitor.refresh_hz, palette(0)
    ));

    // Per variant: `(opened, closed, re-raise sent)` of every repetition, `win::qpc_100ns`.
    type Spans = Vec<(i64, i64, i64)>;
    let mut runs: Vec<(Variant, Spans)> = Vec::new();
    for variant in VARIANTS {
        let mut spans = Vec::new();
        for _ in 0..REPS {
            let mut raised_at = 0i64;
            env.sleep(300);
            let rx = stage.popup_async(
                variant.kind,
                PopupSpec {
                    // Directly below the mirror: above the stage (so visible at A), below
                    // the glass and the mirror (so no re-raise is needed).
                    below: if variant.below { mirror } else { None },
                    ..spec
                },
            );
            if variant.raise {
                // The shell re-raises the bar once a popup of another program shows.
                let started = std::time::Instant::now();
                while started.elapsed() < Duration::from_millis(400) {
                    let seen = watcher.last().is_some_and(|f| {
                        crate::selftest::support::analysis::differs(f.px[0], palette(0), THRESHOLD)
                    });
                    if seen {
                        raised_at = qpc_100ns();
                        let _ = env.proxy.send_event(UserEvent::RaiseGlass);
                        break;
                    }
                    std::thread::sleep(Duration::from_micros(300));
                }
            }
            match rx.recv() {
                Ok(span) => spans.push((span.opened, span.closed, raised_at)),
                Err(_) => spans.push((0, 0, raised_at)),
            }
        }
        runs.push((variant, spans));
    }
    env.sleep(400);
    let samples = env.taps.probe.finish();
    let frames = watcher.finish();

    let period = env.period_100ns();
    let a_series: Vec<(i64, [u8; 3])> = frames.iter().map(|f| (f.time, f.px[0])).collect();
    let b_series: Vec<(i64, [u8; 3])> = samples.iter().map(|s| (s.time, s.rgb[0])).collect();
    let base = palette(0);
    let hold = HOLD.as_micros() as i64 * 10;
    let mut csv = String::from("variant,rep,appear_lag_ms,appear_lag_frames,vanish_lag_ms,vanish_lag_frames\n");

    for (variant, spans) in &runs {
        let (mut appear, mut vanish): (Vec<i64>, Vec<i64>) = (Vec::new(), Vec::new());
        let mut missed = 0;
        for (i, &(opened, _closed, raised_at)) in spans.iter().enumerate() {
            let t_a = first_differing(&a_series, opened, base, THRESHOLD);
            let t_b = t_a.and_then(|ta| first_differing(&b_series, ta - period * 2, base, THRESHOLD));
            let (Some(t_a), Some(t_b)) = (t_a, t_b) else {
                missed += 1;
                let _ = writeln!(csv, "{},{i},,never,,", variant.name);
                continue;
            };
            let lag = (t_b - t_a).max(0);
            // Where the time went: screen -> re-raise sent by the driver -> source.
            if raised_at != 0 {
                rep.line(format!(
                    "    rep {i}: A shows the popup, {:.1} ms later the driver sends the re-raise, {:.1} ms after that the source shows it",
                    (raised_at - t_a) as f64 / 10_000.0,
                    (t_b - raised_at) as f64 / 10_000.0
                ));
            }
            appear.push(lag);
            // Gone again, measured from the middle of the hold.
            let after = t_a + hold / 2;
            let gone = first_back(&a_series, after, base, THRESHOLD).and_then(|ga| {
                first_back(&b_series, after, base, THRESHOLD).map(|gb| (gb - ga).max(0))
            });
            if let Some(g) = gone {
                vanish.push(g);
            }
            let _ = writeln!(
                csv,
                "{},{i},{:.2},{},{},{}",
                variant.name,
                lag as f64 / 10_000.0,
                frames_of(lag, period),
                gone.map_or(String::new(), |g| format!("{:.2}", g as f64 / 10_000.0)),
                gone.map_or(String::new(), |g| frames_of(g, period).to_string()),
            );
        }
        appear.sort_unstable();
        vanish.sort_unstable();
        let stat = |v: &[i64]| {
            if v.is_empty() {
                "none".to_string()
            } else {
                format!(
                    "p50 {:.1} ms ({} frames), max {:.1} ms ({} frames)",
                    percentile(v, 0.5) as f64 / 10_000.0,
                    frames_of(percentile(v, 0.5), period),
                    v[v.len() - 1] as f64 / 10_000.0,
                    frames_of(v[v.len() - 1], period)
                )
            }
        };
        rep.line(format!(
            "{}: appeared at A in {} of {REPS}, reached the source in {}; appear lag {}; vanish lag {}",
            variant.name,
            REPS - spans.iter().filter(|s| first_differing(&a_series, s.0, base, THRESHOLD).is_none()).count(),
            appear.len(),
            stat(&appear),
            stat(&vanish)
        ));
        let max_frames = appear.last().map_or(u32::MAX, |&l| frames_of(l, period));
        rep.check(
            &format!("{}: every popup in the source within 3 frames", variant.name),
            missed == 0 && !appear.is_empty() && max_frames <= 3,
            format!(
                "{} of {REPS} reached the source, worst {} frames",
                appear.len(),
                if appear.is_empty() { "-".into() } else { max_frames.to_string() }
            ),
        );
    }
    let path = env.out_path(&format!("popups-{}.csv", env.source_slug()));
    match fs::write(&path, csv) {
        Ok(()) => rep.line(format!("per-popup lags: {}", path.display())),
        Err(e) => rep.line(format!("could not write {}: {e}", path.display())),
    }
    rep
}
