//! Summaries of an event log: counts per source per phase, and bursts (one burst is roughly one user action).

use std::collections::BTreeMap;

use crate::watch::Ev;

const BURST_GAP_MS: f64 = 300.0;

fn counts(evs: &[&Ev]) -> String {
    let mut m: BTreeMap<&str, usize> = BTreeMap::new();
    for e in evs {
        *m.entry(e.src).or_default() += 1;
    }
    format!("{m:?}")
}

pub fn summary(evs: &[Ev], names: &[&str], secs: &[f64]) {
    for (i, name) in names.iter().enumerate() {
        let mine: Vec<&Ev> = evs.iter().filter(|e| e.phase == i).collect();
        let per_min = if secs[i] > 0.0 {
            mine.len() as f64 * 60.0 / secs[i]
        } else {
            0.0
        };
        println!(
            "phase {name}: {:.0} s, {} events ({per_min:.1}/min): {}",
            secs[i],
            mine.len(),
            counts(&mine)
        );
    }
}

/// Bursts of events in `phase`: start, duration, per-source count and first offset.
pub fn bursts(evs: &[Ev], phase: usize) {
    let mine: Vec<&Ev> = evs.iter().filter(|e| e.phase == phase).collect();
    let mut groups: Vec<Vec<&Ev>> = Vec::new();
    for e in mine {
        match groups.last_mut() {
            Some(g) if e.t_ms - g.last().unwrap().t_ms <= BURST_GAP_MS => g.push(e),
            _ => groups.push(vec![e]),
        }
    }
    println!(
        "{} bursts (gap > {BURST_GAP_MS} ms starts a new one) in phase {phase}",
        groups.len()
    );
    for g in groups.iter().take(40) {
        let t0 = g[0].t_ms;
        let mut per: BTreeMap<&str, (usize, f64)> = BTreeMap::new();
        for e in g {
            per.entry(e.src).or_insert((0, e.t_ms - t0)).0 += 1;
        }
        let parts: Vec<String> = per
            .iter()
            .map(|(s, (n, off))| format!("{s} x{n} (+{off:.0} ms)"))
            .collect();
        println!(
            "  @{:.1}s span {:.0} ms: {}",
            t0 / 1000.0,
            g.last().unwrap().t_ms - t0,
            parts.join(", ")
        );
    }
}

/// The distinct `info` shapes of one source, with counts (shapes carry types and classes, never names).
pub fn shapes(evs: &[Ev], src: &str) {
    let mut m: BTreeMap<String, usize> = BTreeMap::new();
    for e in evs.iter().filter(|e| e.src == src) {
        let shape: String = e.info.replace(|c: char| c.is_ascii_digit(), "#");
        *m.entry(shape).or_default() += 1;
    }
    let mut v: Vec<_> = m.into_iter().collect();
    v.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    for (s, n) in v.into_iter().take(8) {
        println!("  {src} x{n}: {s}");
    }
}
