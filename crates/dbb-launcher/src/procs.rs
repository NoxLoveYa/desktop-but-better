//! The kill mode's list: processes grouped into programs, ranking, memory text and the default selection rule
//! (`docs/launcher-extras.md` §3.3).

use std::cmp::Reverse;

use crate::catalog::{Folded, ProcItem};
use crate::fold::{fold, is_separator};
use crate::intent::ProcRef;
use crate::matcher::{self, Tier, KEYWORD_PENALTY};

/// Rows of the kill mode.
pub const MAX_PROCS: usize = 8;
/// Folded characters, separators not counted, the argument needs before the first row is selected.
pub const MIN_SELECT_CHARS: usize = 2;

/// One process of the listing, with the name and the window count the shell joined to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawProc {
    pub pid: u32,
    /// FILETIME.
    pub created: u64,
    /// The display name of the process: its window's app name, else its file description, else the file name.
    pub name: String,
    /// The image file name, `"chrome.exe"`.
    pub image: String,
    pub path: Option<String>,
    /// Bytes.
    pub memory: Option<u64>,
    /// Tracked top-level windows of this process.
    pub windows: usize,
    pub elevated: bool,
}

/// The row key of the program the process belongs to: `proc:<path lower-case>`, the file name when the path is unknown.
fn group_key(p: &RawProc) -> String {
    format!(
        "proc:{}",
        p.path.as_deref().unwrap_or(&p.image).to_lowercase()
    )
}

/// Groups the processes of one image path into one program each (§3.3.2), in the order of their first process. The
/// name is the first one of a process that has a window, else the first one; memory and windows are summed (memory
/// stays `None` when no process knows it); the group keeps which of its processes are elevated.
pub fn group(raw: &[RawProc]) -> Vec<ProcItem> {
    let mut items: Vec<ProcItem> = Vec::new();
    for p in raw {
        let key = group_key(p);
        let r = ProcRef {
            pid: p.pid,
            created: p.created,
        };
        let Some(item) = items.iter_mut().find(|i| i.key == key) else {
            items.push(ProcItem {
                key,
                name: p.name.clone(),
                image: p.image.clone(),
                path: p.path.clone(),
                procs: vec![r],
                memory: p.memory,
                windows: p.windows,
                admin: if p.elevated { vec![r] } else { Vec::new() },
            });
            continue;
        };
        if item.windows == 0 && p.windows > 0 {
            item.name.clone_from(&p.name);
        }
        item.procs.push(r);
        item.memory = match (item.memory, p.memory) {
            (Some(a), Some(b)) => Some(a + b),
            (a, b) => a.or(b),
        };
        item.windows += p.windows;
        if p.elevated {
            item.admin.push(r);
        }
    }
    items
}

/// The memory a row shows, `"24 MB"`, `"2.1 GB"` (one decimal below 10, with `decimal` as the separator).
pub fn memory_text(bytes: u64, decimal: char) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1023.5 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit > 0 && (value * 10.0).round() < 100.0 {
        let tenths = (value * 10.0).round() as u64;
        format!("{}{decimal}{} {}", tenths / 10, tenths % 10, UNITS[unit])
    } else {
        format!("{:.0} {}", value, UNITS[unit])
    }
}

/// The second text of a row: `chrome.exe · 31 processes · 2.1 GB`, `notepad.exe · PID 4312 · 24 MB`, plus
/// ` · Administrator` when elevated.
pub fn detail(item: &ProcItem, decimal: char) -> String {
    let count = match item.procs.as_slice() {
        [one] => format!("PID {}", one.pid),
        many => format!("{} processes", many.len()),
    };
    let mut parts = vec![item.image.clone(), count];
    parts.extend(item.memory.map(|m| memory_text(m, decimal)));
    if item.has_admin() {
        parts.push("Administrator".to_owned());
    }
    parts.join(" \u{b7} ")
}

/// Whether the first row is selected for this argument: two or more characters that are not separators.
pub fn selects_first(arg: &str) -> bool {
    fold(arg).text.chars().filter(|c| !is_separator(*c)).count() >= MIN_SELECT_CHARS
}

/// The file name without `.exe`: the keyword of a program.
fn stem(image: &str) -> &str {
    let cut = image.len().saturating_sub(4);
    match image.get(cut..) {
        Some(ext) if ext.eq_ignore_ascii_case(".exe") => &image[..cut],
        _ => image,
    }
}

/// The score of the name or the file name (a keyword, minus 150); no fuzzy tier.
fn score(item: &ProcItem, query: &Folded) -> Option<i32> {
    let usable = |m: (Tier, i32), penalty: i32| (m.0 != Tier::Fuzzy).then_some(m.1 - penalty);
    let name = matcher::score(&fold(&item.name), query).and_then(|m| usable(m, 0));
    let file =
        matcher::score(&fold(stem(&item.image)), query).and_then(|m| usable(m, KEYWORD_PENALTY));
    name.max(file)
}

/// The one process with this pid, as its own row (`kill 4312`). The memory is the group's when the process is alone in
/// it, else unknown.
fn pid_row(items: &[ProcItem], pid: u32) -> Option<(usize, ProcItem)> {
    let (at, group) = items
        .iter()
        .enumerate()
        .find(|(_, g)| g.procs.iter().any(|p| p.pid == pid))?;
    let one = *group.procs.iter().find(|p| p.pid == pid)?;
    let single = group.procs.len() == 1;
    Some((
        at,
        ProcItem {
            key: format!("pid:{pid}"),
            procs: vec![one],
            memory: group.memory.filter(|_| single),
            admin: group.admin.iter().copied().filter(|p| *p == one).collect(),
            ..group.clone()
        },
    ))
}

/// The rows of the kill mode for `arg` (§3.3.2), at most 8. An empty argument gives the programs using the most
/// memory. A number gives the process with that pid first. Names match from exact to substring, no fuzzy; ties: more
/// memory first.
pub fn rank(items: &[ProcItem], arg: &str) -> Vec<ProcItem> {
    let arg = arg.trim();
    let by_memory = |a: &ProcItem, b: &ProcItem| b.memory.cmp(&a.memory);
    if arg.is_empty() {
        let mut all = items.to_vec();
        all.sort_by_key(|i| Reverse(i.memory.unwrap_or(0)));
        all.truncate(MAX_PROCS);
        return all;
    }
    let pid = arg
        .bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| arg.parse::<u32>().ok())
        .flatten()
        .and_then(|pid| pid_row(items, pid));
    let query = fold(arg);
    let mut scored: Vec<(&ProcItem, i32)> = items
        .iter()
        .enumerate()
        .filter(|(i, _)| pid.as_ref().is_none_or(|(at, _)| at != i))
        .filter_map(|(_, item)| Some((item, score(item, &query)?)))
        .collect();
    scored.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| by_memory(a.0, b.0))
            .then_with(|| a.0.name.cmp(&b.0.name))
    });
    let mut out: Vec<ProcItem> = pid.map(|(_, row)| row).into_iter().collect();
    out.extend(scored.into_iter().map(|(item, _)| item.clone()));
    out.truncate(MAX_PROCS);
    out
}

#[cfg(test)]
mod tests;
