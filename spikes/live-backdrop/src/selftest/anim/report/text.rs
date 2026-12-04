//! The verdict, the text, the CSV and the Rust source of a summary.

use super::*;

/// One cell of the animation matrix: what DWM did on screen (`none` = the window appeared,
/// disappeared or jumped in one frame): `fade` when frames between 5 % and 95 % opacity were seen,
/// `scale`, `slide`, `morph` for a window rectangle that moved.
pub fn verdict(s: &Summary) -> String {
    let frames = |v: &Option<Spread>| v.is_some_and(|v| v.mean >= 4.0);
    let mut parts = Vec::new();
    if s.fade_frames.is_some_and(|f| f.mean >= 3.0) {
        parts.push("fade");
    }
    if frames(&s.scale_frames) {
        parts.push("scale");
    } else if frames(&s.move_frames) {
        parts.push("slide");
    }
    if frames(&s.morph_frames) {
        parts.push("morph");
    }
    if parts.is_empty() {
        "none".to_string()
    } else {
        parts.join("+")
    }
}
/// How the thumbnail of the window behaved: `drawn` (still drawn at the end of the recording), or the
/// time it went blank.
pub fn thumb_verdict(s: &Summary) -> String {
    match (s.thumb_runs, s.thumb_blank, s.thumb_life) {
        (0, ..) => "-".to_string(),
        (_, 0, _) => "drawn".to_string(),
        (n, blank, Some(life)) if blank == n => format!("blank {:.0} ms", life.mean),
        (n, blank, Some(life)) => format!("blank {:.0} ms in {blank}/{n}", life.mean),
        _ => "?".to_string(),
    }
}

pub(super) fn spread_text(s: &Option<Spread>, unit: &str) -> String {
    s.map_or("-".to_string(), |s| {
        format!(
            "{:.1}{unit} +-{:.1} [{:.1}..{:.1}] (n={})",
            s.mean, s.sd, s.min, s.max, s.n
        )
    })
}

pub(super) fn fit_text(f: &SignalFit) -> String {
    let mut s = String::new();
    if !f.animated {
        let _ = write!(
            s,
            "{:<8} no animation (range {:.3}{})",
            f.name, f.range, f.unit
        );
        return s;
    }
    let Some(fit) = f.fit else {
        let _ = write!(
            s,
            "{:<8} animated (range {:.3}{}) but too few samples to fit",
            f.name, f.range, f.unit
        );
        return s;
    };
    let c = fit.curve;
    let _ = write!(
        s,
        "{:<8} {:.3} -> {:.3}{} delay {:.1} ms duration {:.1} ms bezier({:.2}, {:.2}, {:.2}, {:.2}) rms {:.4}{} (unaligned {:.4}{}) over {} samples; t10 {}; t50 {}; t90 {}",
        f.name,
        c.from,
        c.to,
        f.unit,
        c.delay_ms,
        c.duration_ms,
        c.bezier[0],
        c.bezier[1],
        c.bezier[2],
        c.bezier[3],
        fit.rms,
        f.unit,
        f.rms_unaligned.unwrap_or(fit.rms),
        f.unit,
        fit.samples,
        spread_text(&f.t10, " ms"),
        spread_text(&f.t50, " ms"),
        spread_text(&f.t90, " ms"),
    );
    if f.table.iter().any(Option::is_some) {
        let t: Vec<String> = f
            .table
            .iter()
            .map(|v| v.map_or("-".to_string(), |v| format!("{v:.2}")))
            .collect();
        let _ = write!(
            s,
            "\n             measured progress in 8 bins: {}",
            t.join(" ")
        );
    }
    s
}

/// The text of one summary (the log and `anim-curves.txt`).
pub fn summary_text(s: &Summary) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{} / {}: {} runs; frames per run {}; frames mid-fade {}; first seen {}; WinEvent after the call {} ({}); the call took {}",
        s.event.name(),
        s.kind.name(),
        s.runs,
        spread_text(&s.frames, ""),
        spread_text(&s.fade_frames, ""),
        spread_text(&s.first_win, " ms"),
        spread_text(&s.hook, " ms"),
        s.hook_kinds.join(", "),
        spread_text(&s.call, " ms")
    );
    for f in &s.signals {
        let _ = writeln!(out, "    {}", fit_text(f));
    }
    if s.thumb_runs > 0 {
        let _ = writeln!(
            out,
            "    thumbnail: first drawn {}; went blank in {} of {} runs{}",
            spread_text(&s.first_thumb, " ms"),
            s.thumb_blank,
            s.thumb_runs,
            if s.thumb_blank > 0 {
                format!(", after {}", spread_text(&s.thumb_life, " ms"))
            } else {
                format!(
                    ", still drawn when the recording ended ({:.0} ms)",
                    s.recorded_ms
                )
            }
        );
        for f in &s.thumb_signals {
            let _ = writeln!(out, "      thumbnail {}", fit_text(f));
        }
    }
    if s.jump_ms.is_some() {
        let _ = writeln!(
            out,
            "    largest one-frame step of the right edge: {} at {}",
            spread_text(&s.jump_px, " px"),
            spread_text(&s.jump_ms, " ms")
        );
    }
    if s.anchors.len() >= 2 {
        let spread = |f: &dyn Fn(&AnchorRun) -> Option<f64>| {
            Spread::of(&s.anchors.iter().filter_map(f).collect::<Vec<_>>())
        };
        let show = |v: Option<Spread>| {
            v.map_or("-".to_string(), |v| format!("{:.1} +-{:.2}", v.mean, v.sd))
        };
        let _ = writeln!(
            out,
            "    scale anchor over {} runs: absolute ({}, {}); offset from the window rect centre ({}, {}) px",
            s.anchors.len(),
            show(spread(&|a| Some(a.anchor.0))),
            show(spread(&|a| Some(a.anchor.1))),
            show(spread(&|a| a.window_centre.map(|c| a.anchor.0 - c.0))),
            show(spread(&|a| a.window_centre.map(|c| a.anchor.1 - c.1))),
        );
    }
    for (i, a) in s.anchors.iter().enumerate().take(2) {
        let p = |v: Option<(f64, f64)>| {
            v.map_or("-".to_string(), |v| format!("({:.0}, {:.0})", v.0, v.1))
        };
        let _ = writeln!(
            out,
            "    scale anchor run {i}: ({:.1}, {:.1}); window rect centre {}, visible frame centre {}, cursor {}",
            a.anchor.0,
            a.anchor.1,
            p(a.window_centre),
            p(a.frame_centre),
            p(a.cursor)
        );
    }
    if !s.last_seen.is_empty() {
        let mean = |i: usize| {
            s.last_seen
                .iter()
                .map(|v| [v.0, v.1, v.2, v.3][i])
                .sum::<f64>()
                / s.last_seen.len() as f64
        };
        let _ = writeln!(
            out,
            "    last seen (mean of {} runs): centre ({:.0}, {:.0}), scale {:.3}, opacity {:.2}",
            s.last_seen.len(),
            mean(0),
            mean(1),
            mean(2),
            mean(3)
        );
    }
    out
}

pub(super) fn opt(v: Option<f32>) -> String {
    v.map_or(String::new(), |v| format!("{v:.2}"))
}

/// One CSV per (event, kind): one row per compositor frame of every run.
pub fn write_csv(
    dir: &Path,
    event: Event,
    kind: WindowKind,
    traces: &[RunTrace],
    header: &str,
) -> Result<std::path::PathBuf, String> {
    let _ = fs::create_dir_all(dir);
    let path = dir.join(format!("anim-{}-{}.csv", event.name(), kind.name()));
    let mut out = String::new();
    let _ = writeln!(out, "# {header}");
    let _ = writeln!(out, "# t_ms: after the Win32 call, on the clock of the capture frames; edges are the client area, monitor pixels");
    out.push_str("run,t_ms,win,left,right,top,bottom,opacity,thumb,t_left,t_right,t_top,t_bottom,t_opacity\n");
    for trace in traces {
        for p in &trace.points {
            let w = p.win;
            let t = p.thumb;
            let _ = writeln!(
                out,
                "{},{:.2},{},{},{},{},{},{},{},{},{},{},{},{}",
                trace.run,
                p.t_ms,
                u8::from(w.is_some()),
                opt(w.map(|b| b.left)),
                opt(w.map(|b| b.right)),
                opt(w.map(|b| b.top)),
                opt(w.map(|b| b.bottom)),
                opt(w.map(|b| b.opacity)),
                u8::from(t.is_some()),
                opt(t.map(|b| b.left)),
                opt(t.map(|b| b.right)),
                opt(t.map(|b| b.top)),
                opt(t.map(|b| b.bottom)),
                opt(t.map(|b| b.opacity)),
            );
        }
    }
    fs::write(&path, out).map_err(|e| format!("write {}: {e}", path.display()))?;
    Ok(path)
}

/// The fitted curves of a summary as Rust source for `anim_curves.rs`, one constant per fitted signal.
pub fn curves_rust(s: &Summary) -> String {
    let mut out = String::new();
    for f in &s.signals {
        let Some(fit) = f.fit.filter(|_| f.animated) else {
            continue;
        };
        let c = fit.curve;
        let name = format!("{}_{}", s.event.name().replace('-', "_"), f.name).to_uppercase();
        let _ = writeln!(
            out,
            "// {} / {}: rms {:.4}{} over {} samples\npub const {name}: Curve = Curve {{ from: {:.4}, to: {:.4}, delay_ms: {:.1}, duration_ms: {:.1}, bezier: [{:.3}, {:.3}, {:.3}, {:.3}] }};",
            s.event.name(),
            s.kind.name(),
            fit.rms,
            f.unit,
            fit.samples,
            c.from,
            c.to,
            c.delay_ms,
            c.duration_ms,
            c.bezier[0],
            c.bezier[1],
            c.bezier[2],
            c.bezier[3]
        );
    }
    out
}
