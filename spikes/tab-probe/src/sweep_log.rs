//! Crash-safe record of a `sweep`: one tab-separated line per event and per ground-truth change, written and flushed as
//! it happens, so a run that dies still leaves its data. `tab-probe report <log>` builds the normal report from it.
//!
//! ```text
//! H  <exe>  <top_pid>
//! W  <t_ms> <event> <obj> <hwnd>           WinEvent (numbers only)
//! U  <t_ms> <family> <detail>              UIA event, detail = Type[class|automationId], never a name
//! O  <t_ms>                                focus change of another process (counted by the report)
//! C  <t_prev> <t> <len> <hash> <len> <hash> <replaced>    real tab change (document re-read)
//! Z  <run_ms>                              normal end of the run (absent after a crash)
//! ```

use std::fs::File;
use std::io::Write;
use std::path::PathBuf;

use crate::sweep::{Ev, Key};
use crate::sweep_run::{Change, Sig};

/// Where logs go: `spikes/tab-probe/out/` (ignored by git), whatever the working directory.
const OUT_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/out");

pub fn header_line(exe: &str, top_pid: u32) -> String {
    format!("H\t{exe}\t{top_pid}\n")
}

pub fn event_line(t_ms: f64, key: &Key) -> String {
    match key {
        Key::Win { event, obj, hwnd } => format!("W\t{t_ms:.3}\t{event}\t{obj}\t{hwnd}\n"),
        Key::Uia { fam, detail } => format!("U\t{t_ms:.3}\t{fam}\t{detail}\n"),
    }
}

pub fn other_focus_line(t_ms: f64) -> String {
    format!("O\t{t_ms:.3}\n")
}

pub fn change_line(c: &Change) -> String {
    format!(
        "C\t{:.3}\t{:.3}\t{}\t{}\t{}\t{}\t{}\n",
        c.t_prev, c.t, c.before.len, c.before.hash, c.after.len, c.after.hash, c.replaced as u8
    )
}

pub fn end_line(run_ms: f64) -> String {
    format!("Z\t{run_ms:.3}\n")
}

/// `sweep-YYYYMMDD-HHMMSS.log` in UTC (no clock crate needed: civil date from the epoch day).
fn file_name(epoch_s: u64) -> String {
    let (days, sod) = ((epoch_s / 86_400) as i64, epoch_s % 86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!(
        "sweep-{y:04}{m:02}{d:02}-{:02}{:02}{:02}.log",
        sod / 3600,
        sod / 60 % 60,
        sod % 60
    )
}

/// Create the log file (and `out/`) and write the header line.
pub fn create(exe: &str, top_pid: u32) -> std::io::Result<(File, PathBuf)> {
    std::fs::create_dir_all(OUT_DIR)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let path = PathBuf::from(OUT_DIR).join(file_name(now));
    let mut f = File::create(&path)?;
    f.write_all(header_line(exe, top_pid).as_bytes())?;
    Ok((f, path))
}

/// What a log file holds.
#[derive(Default)]
pub struct Loaded {
    pub top_pid: u32,
    pub evs: Vec<Ev>,
    pub changes: Vec<Change>,
    pub focus_other: u64,
    /// `Z` line; `None` when the run did not end normally.
    pub run_ms: Option<f64>,
}

fn parse_change(f: &[&str]) -> Option<Change> {
    let sig = |l: &str, h: &str| -> Option<Sig> {
        Some(Sig {
            len: l.parse().ok()?,
            hash: h.parse().ok()?,
        })
    };
    Some(Change {
        t_prev: f.get(1)?.parse().ok()?,
        t: f.get(2)?.parse().ok()?,
        before: sig(f.get(3)?, f.get(4)?)?,
        after: sig(f.get(5)?, f.get(6)?)?,
        replaced: *f.get(7)? == "1",
    })
}

fn parse_event(f: &[&str]) -> Option<Ev> {
    let t_ms = f.get(1)?.parse().ok()?;
    let key = match *f.first()? {
        "W" => Key::Win {
            event: f.get(2)?.parse().ok()?,
            obj: f.get(3)?.parse().ok()?,
            hwnd: f.get(4)?.parse().ok()?,
        },
        _ => Key::Uia {
            fam: f.get(2)?.to_string().into(),
            detail: f.get(3)?.to_string(),
        },
    };
    Some(Ev { t_ms, key })
}

/// Parse a log. A line that does not parse (the last one of a killed run can be cut) is skipped.
pub fn parse(text: &str) -> Loaded {
    let mut out = Loaded::default();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        match f.first().copied() {
            Some("H") => out.top_pid = f.get(2).and_then(|s| s.parse().ok()).unwrap_or(0),
            Some("W" | "U") => out.evs.extend(parse_event(&f)),
            Some("O") => out.focus_other += 1,
            Some("C") => out.changes.extend(parse_change(&f)),
            Some("Z") => out.run_ms = f.get(1).and_then(|s| s.parse().ok()),
            _ => {}
        }
    }
    out
}

/// `tab-probe report <log>`: the end-of-run report of a `sweep`, built from its log.
pub fn report(path: &str) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let l = parse(&text);
    // A crashed run has no end line: the run lasted at least until the last thing recorded.
    let last = l
        .evs
        .iter()
        .map(|e| e.t_ms)
        .chain(l.changes.iter().map(|c| c.t))
        .fold(0.0, f64::max);
    let run_ms = l.run_ms.unwrap_or(last).max(1.0);
    println!(
        "log {path}: {} events, {} changes, run {:.0} s ({})",
        l.evs.len(),
        l.changes.len(),
        run_ms / 1000.0,
        if l.run_ms.is_some() {
            "ended normally"
        } else {
            "no end line: the run died; length = last record"
        }
    );
    crate::sweep_report::print(l.evs, &l.changes, run_ms, l.top_pid, l.focus_other);
    Ok(())
}

#[cfg(test)]
mod tests;
