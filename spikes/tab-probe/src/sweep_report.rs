//! Report of a `sweep`: counts per event kind (the noise), the events around each real tab change, and a table of which
//! kinds show up around every change and rarely elsewhere. Details are `Type[class|automationId]`; never a Name.

use std::collections::{BTreeMap, HashMap};

use crate::sweep::{Ev, Key};
use crate::sweep_run::Change;
use crate::win::window_class_pid;

/// A real change happened somewhere between two re-reads; events this far outside that span still count as near.
const NEAR_MS: f64 = 500.0;
/// Kinds listed per change and in the tables.
const LIST: usize = 20;

fn win_event_name(e: u32) -> String {
    let n = match e {
        0x03 => "SYSTEM_FOREGROUND",
        0x0A => "SYSTEM_MOVESIZESTART",
        0x0B => "SYSTEM_MOVESIZEEND",
        0x14 => "SYSTEM_SWITCHSTART",
        0x15 => "SYSTEM_SWITCHEND",
        0x16 => "SYSTEM_MINIMIZESTART",
        0x17 => "SYSTEM_MINIMIZEEND",
        0x8000 => "OBJECT_CREATE",
        0x8001 => "OBJECT_DESTROY",
        0x8002 => "OBJECT_SHOW",
        0x8003 => "OBJECT_HIDE",
        0x8004 => "OBJECT_REORDER",
        0x8005 => "OBJECT_FOCUS",
        0x8006 => "OBJECT_SELECTION",
        0x8007 => "OBJECT_SELECTIONADD",
        0x8008 => "OBJECT_SELECTIONREMOVE",
        0x8009 => "OBJECT_SELECTIONWITHIN",
        0x800A => "OBJECT_STATECHANGE",
        0x800B => "OBJECT_LOCATIONCHANGE",
        0x800C => "OBJECT_NAMECHANGE",
        0x800D => "OBJECT_DESCRIPTIONCHANGE",
        0x800E => "OBJECT_VALUECHANGE",
        0x800F => "OBJECT_PARENTCHANGE",
        0x8010 => "OBJECT_HELPCHANGE",
        0x8011 => "OBJECT_DEFACTIONCHANGE",
        0x8012 => "OBJECT_ACCELERATORCHANGE",
        0x8013 => "OBJECT_INVOKED",
        0x8014 => "OBJECT_TEXTSELECTIONCHANGED",
        0x8015 => "OBJECT_CONTENTSCROLLED",
        0x8019 => "OBJECT_LIVEREGIONCHANGED",
        0x8020 => "OBJECT_HOSTEDOBJECTSINVALIDATED",
        0x8021 => "OBJECT_DRAGSTART",
        0x8030 => "OBJECT_IME_SHOW",
        0x8031 => "OBJECT_IME_HIDE",
        0x8032 => "OBJECT_IME_CHANGE",
        0x8033 => "OBJECT_TEXTEDIT_CONVERSIONTARGETCHANGED",
        _ => return format!("0x{e:04X}"),
    };
    format!("0x{e:04X} {n}")
}

fn obj_name(o: i32) -> String {
    match o {
        0 => "WINDOW".into(),
        -1 => "SYSMENU".into(),
        -2 => "TITLEBAR".into(),
        -3 => "MENU".into(),
        -4 => "CLIENT".into(),
        -5 => "VSCROLL".into(),
        -6 => "HSCROLL".into(),
        -7 => "SIZEGRIP".into(),
        -8 => "CARET".into(),
        -9 => "CURSOR".into(),
        -10 => "ALERT".into(),
        -11 => "SOUND".into(),
        -12 => "QUERYCLASSNAMEIDX".into(),
        -16 => "NATIVEOM".into(),
        n => n.to_string(),
    }
}

/// Class of every window a WinEvent named, `@other` when it belongs to another process than the main one.
fn window_tags(evs: &[Ev], top_pid: u32) -> HashMap<isize, String> {
    let mut tags = HashMap::new();
    for e in evs {
        let Key::Win { hwnd, .. } = e.key else {
            continue;
        };
        tags.entry(hwnd).or_insert_with(|| {
            if hwnd == 0 {
                return "nowin".to_string();
            }
            match window_class_pid(windows::Win32::Foundation::HWND(hwnd as *mut _)) {
                None => "<gone>".to_string(),
                Some((c, pid)) if pid == top_pid => c,
                Some((c, pid)) => format!("{c}@pid{pid}"),
            }
        });
    }
    tags
}

fn family(k: &Key) -> &'static str {
    match k {
        Key::Win { .. } => "winevent",
        Key::Uia { fam, .. } => fam,
    }
}

fn kind_string(k: &Key, tags: &HashMap<isize, String>) -> String {
    match k {
        Key::Win { event, obj, hwnd } => format!(
            "we {} obj={} [{}]",
            win_event_name(*event),
            obj_name(*obj),
            tags.get(hwnd).map_or("?", |s| s)
        ),
        Key::Uia { fam, detail } => format!("{fam} {detail}"),
    }
}

/// Each distinct kind string gets an id; `ids[i]` is the kind of event `i`.
struct Kinds {
    names: Vec<String>,
    ids: Vec<usize>,
    totals: Vec<usize>,
}

fn intern(evs: &[Ev], tags: &HashMap<isize, String>) -> Kinds {
    let mut k = Kinds {
        names: Vec::new(),
        ids: Vec::with_capacity(evs.len()),
        totals: Vec::new(),
    };
    let mut seen: HashMap<String, usize> = HashMap::new();
    for e in evs {
        let s = kind_string(&e.key, tags);
        let id = *seen.entry(s.clone()).or_insert_with(|| {
            k.names.push(s);
            k.totals.push(0);
            k.names.len() - 1
        });
        k.totals[id] += 1;
        k.ids.push(id);
    }
    k
}

fn print_families(evs: &[Ev], run_ms: f64, focus_other: u64) {
    let mut m: BTreeMap<&str, usize> = BTreeMap::new();
    for e in evs {
        *m.entry(family(&e.key)).or_default() += 1;
    }
    println!(
        "\n== events per family over {:.0} s ({} total) ==",
        run_ms / 1000.0,
        evs.len()
    );
    for (f, n) in &m {
        println!("  {f}: {n} ({:.1}/min)", *n as f64 * 60_000.0 / run_ms);
    }
    println!("  (uia focus changes of other processes, counted only: {focus_other})");
}

fn print_winevents(evs: &[Ev], tags: &HashMap<isize, String>) {
    type Objs<'a> = HashMap<(i32, &'a str), usize>;
    let mut by: BTreeMap<u32, (usize, Objs)> = BTreeMap::new();
    for e in evs {
        if let Key::Win { event, obj, hwnd } = &e.key {
            let slot = by.entry(*event).or_default();
            slot.0 += 1;
            let tag = tags.get(hwnd).map_or("?", |s| s);
            *slot.1.entry((*obj, tag)).or_default() += 1;
        }
    }
    println!("\n== WinEvents by event id, top object ids [window class] ==");
    let mut rows: Vec<_> = by.into_iter().collect();
    rows.sort_by_key(|(_, (n, _))| std::cmp::Reverse(*n));
    for (event, (n, objs)) in rows {
        let mut o: Vec<_> = objs.into_iter().collect();
        o.sort_by_key(|(_, c)| std::cmp::Reverse(*c));
        let top: Vec<String> = o
            .iter()
            .take(4)
            .map(|((obj, tag), c)| format!("obj={} [{tag}] x{c}", obj_name(*obj)))
            .collect();
        println!("  {} x{n}: {}", win_event_name(event), top.join("; "));
    }
}

fn print_top_kinds(k: &Kinds) {
    println!("\n== most frequent kinds (the noise) ==");
    let mut v: Vec<usize> = (0..k.names.len()).collect();
    v.sort_by_key(|&i| std::cmp::Reverse(k.totals[i]));
    for i in v.into_iter().take(LIST) {
        println!("  x{} {}", k.totals[i], k.names[i]);
    }
}

/// Index range of the events with `lo <= t_ms <= hi` (`evs` is sorted by time).
fn range(evs: &[Ev], lo: f64, hi: f64) -> std::ops::Range<usize> {
    evs.partition_point(|e| e.t_ms < lo)..evs.partition_point(|e| e.t_ms <= hi)
}

fn print_changes(evs: &[Ev], k: &Kinds, changes: &[Change]) {
    println!("\n== real tab changes (document re-read) and the events around them ==");
    if changes.is_empty() {
        println!("  none seen: nothing to correlate. The counts above show the noise.");
    }
    for (i, c) in changes.iter().enumerate() {
        let r = range(evs, c.t_prev - NEAR_MS, c.t + NEAR_MS);
        // kind id -> (events in the span, first time)
        let mut m: HashMap<usize, (usize, f64)> = HashMap::new();
        for j in r.clone() {
            m.entry(k.ids[j]).or_insert((0, evs[j].t_ms)).0 += 1;
        }
        println!(
            "  change #{} at {:.1} s: {} -> {} (element replaced: {}); it happened in the {:.1} s before; events from {:.1} to {:.1} s: {} events, {} kinds (rarest first, offset from the read in ms)",
            i + 1,
            c.t / 1000.0,
            c.before,
            c.after,
            c.replaced,
            (c.t - c.t_prev) / 1000.0,
            (c.t_prev - NEAR_MS) / 1000.0,
            (c.t + NEAR_MS) / 1000.0,
            r.len(),
            m.len()
        );
        let mut v: Vec<_> = m.into_iter().collect();
        v.sort_by_key(|(id, (_, t))| (k.totals[*id], *t as i64));
        for (id, (n, t)) in v.iter().take(LIST) {
            println!(
                "    x{n} of {} first {:+.0}  {}",
                k.totals[*id],
                t - c.t,
                k.names[*id]
            );
        }
    }
}

/// Union of the spans `(t_prev - NEAR_MS, t + NEAR_MS)`, clamped to the run, sorted and merged.
pub(crate) fn merged_windows(spans: &[(f64, f64)], run_ms: f64) -> Vec<(f64, f64)> {
    let mut w: Vec<(f64, f64)> = spans
        .iter()
        .map(|(a, b)| ((a - NEAR_MS).max(0.0), (b + NEAR_MS).min(run_ms)))
        .collect();
    w.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (lo, hi) in w {
        match out.last_mut() {
            Some(last) if lo <= last.1 => last.1 = last.1.max(hi),
            _ => out.push((lo, hi)),
        }
    }
    out
}

/// Per kind: in how many change windows it appears, how often inside and outside them. A kind that appears in every
/// window and rarely outside is a candidate signal for a tab switch.
fn print_lift(evs: &[Ev], k: &Kinds, changes: &[Change], run_ms: f64) {
    if changes.is_empty() {
        return;
    }
    let spans: Vec<(f64, f64)> = changes.iter().map(|c| (c.t_prev, c.t)).collect();
    let merged = merged_windows(&spans, run_ms);
    let quiet_min = (run_ms - merged.iter().map(|(a, b)| b - a).sum::<f64>()).max(1.0) / 60_000.0;
    let n = k.names.len();
    let mut hits = vec![0usize; n];
    for c in changes {
        let r = range(evs, c.t_prev - NEAR_MS, c.t + NEAR_MS);
        let mut kinds: Vec<usize> = r.map(|j| k.ids[j]).collect();
        kinds.sort_unstable();
        kinds.dedup();
        for id in kinds {
            hits[id] += 1;
        }
    }
    let mut inside = vec![0usize; n];
    for (e, &id) in evs.iter().zip(&k.ids) {
        if merged.iter().any(|(lo, hi)| e.t_ms >= *lo && e.t_ms <= *hi) {
            inside[id] += 1;
        }
    }
    let mut v: Vec<usize> = (0..n).filter(|&i| hits[i] > 0).collect();
    v.sort_by_key(|&i| (std::cmp::Reverse(hits[i]), k.totals[i] - inside[i]));
    println!(
        "\n== candidates: kinds near the {} change(s) (windows cover {:.1} s; {:.1} min outside them) ==",
        changes.len(),
        (run_ms / 60_000.0 - quiet_min) * 60.0,
        quiet_min
    );
    for i in v.into_iter().take(LIST) {
        let out = k.totals[i] - inside[i];
        let star = if hits[i] == changes.len() { "*" } else { " " };
        println!(
            "  {star} in {}/{} windows, {} inside, {out} outside ({:.1}/min): {}",
            hits[i],
            changes.len(),
            inside[i],
            out as f64 / quiet_min,
            k.names[i]
        );
    }
    println!("  (* = in every window)");
}

pub fn print(mut evs: Vec<Ev>, changes: &[Change], run_ms: f64, top_pid: u32, focus_other: u64) {
    evs.sort_by(|a, b| a.t_ms.total_cmp(&b.t_ms));
    let tags = window_tags(&evs, top_pid);
    let kinds = intern(&evs, &tags);
    print_families(&evs, run_ms, focus_other);
    print_winevents(&evs, &tags);
    print_top_kinds(&kinds);
    print_changes(&evs, &kinds, changes);
    print_lift(&evs, &kinds, changes, run_ms);
}

#[cfg(test)]
mod tests;
