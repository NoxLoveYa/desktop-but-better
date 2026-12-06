//! `dbb --diag`: read-only report of the taskbar state (docs/taskbar-hide-restore.md section 10). Build step 4.

use dbb_taskbar::os::{self, Rect, Snapshot};
use dbb_taskbar::state;
use std::fmt::Write as _;
use std::path::PathBuf;

/// `%LOCALAPPDATA%\desktop-but-better\taskbar-state.txt` (6.1).
fn state_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(
        PathBuf::from(base)
            .join("desktop-but-better")
            .join("taskbar-state.txt"),
    )
}

fn rect(r: &Rect) -> String {
    format!(
        "({}, {}, {}, {}) {}x{}",
        r.left,
        r.top,
        r.right,
        r.bottom,
        r.right - r.left,
        r.bottom - r.top
    )
}

/// The report text. Pure formatting: everything it shows is passed in.
fn report(
    s: &Snapshot,
    state_text: Option<Result<String, String>>,
    state_path: Option<&PathBuf>,
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "dbb {} --diag (read-only)", env!("CARGO_PKG_VERSION"));

    windows_version(&mut out, s);
    shell_line(&mut out, s);
    taskbars(&mut out, s);
    abm_state(&mut out, s);
    monitors(&mut out, s);
    foreground(&mut out, s);
    state_file(&mut out, state_text, state_path);

    let _ = writeln!(
        out,
        "instance running: {}",
        if s.instance_running { "yes" } else { "no" }
    );
    out
}

fn windows_version(out: &mut String, s: &Snapshot) {
    match s.version {
        Some(v) => {
            let verdict = if state::build_supported(v.build) {
                "meets"
            } else {
                "BELOW"
            };
            let _ = writeln!(
                out,
                "windows: {}.{}.{} ({verdict} the floor, build >= {})",
                v.major,
                v.minor,
                v.build,
                state::MIN_BUILD
            );
        }
        None => {
            let _ = writeln!(out, "windows: RtlGetVersion failed");
        }
    }
}

fn shell_line(out: &mut String, s: &Snapshot) {
    let _ = writeln!(
        out,
        "shell: pid {} (desktop window hwnd {:#x})",
        opt(s.shell_pid),
        s.shell_hwnd
    );
}

fn taskbars(out: &mut String, s: &Snapshot) {
    let kept = s.taskbars.iter().filter(|t| t.rejected.is_none()).count();
    let _ = writeln!(
        out,
        "taskbars: {kept} kept, {} class matches",
        s.taskbars.len()
    );
    for t in &s.taskbars {
        let _ = writeln!(
            out,
            "  hwnd {:#x} class {} title {:?} pid {} tid {} visible {} rect {}{}",
            t.hwnd,
            t.class,
            t.title,
            t.pid,
            t.tid,
            t.visible,
            rect(&t.rect),
            t.rejected
                .map(|r| format!("  REJECTED: {r}"))
                .unwrap_or_default()
        );
    }
}

fn abm_state(out: &mut String, s: &Snapshot) {
    let _ = writeln!(
        out,
        "ABM_GETSTATE: {:#x} (auto-hide {})",
        s.abm_state,
        if s.abm_state & 1 != 0 { "on" } else { "off" }
    );
}

fn monitors(out: &mut String, s: &Snapshot) {
    let _ = writeln!(out, "monitors: {}", s.monitors.len());
    for m in &s.monitors {
        let _ = writeln!(
            out,
            "  {}{} rcMonitor {} rcWork {}",
            m.device,
            if m.primary { " (primary)" } else { "" },
            rect(&m.rc_monitor),
            rect(&m.rc_work)
        );
    }
}

fn foreground(out: &mut String, s: &Snapshot) {
    match &s.foreground {
        Some(w) => {
            let _ = writeln!(
                out,
                "foreground: hwnd {:#x} class {} title {:?} pid {}",
                w.hwnd, w.class, w.title, w.pid
            );
        }
        None => {
            let _ = writeln!(out, "foreground: none");
        }
    }
}

fn state_file(
    out: &mut String,
    state_text: Option<Result<String, String>>,
    state_path: Option<&PathBuf>,
) {
    let shown = state_path
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "(LOCALAPPDATA not set)".into());
    match state_text {
        None => {
            let _ = writeln!(out, "state file: absent ({shown})");
        }
        Some(Err(e)) => {
            let _ = writeln!(out, "state file: unreadable ({shown}): {e}");
        }
        Some(Ok(text)) => {
            let _ = writeln!(out, "state file: {shown}");
            for line in text.lines() {
                let _ = writeln!(out, "  | {line}");
            }
            match state::parse(&text) {
                Ok(f) => {
                    let _ = writeln!(
                        out,
                        "  parsed: pid {} pid_created {} restore_autohide {}",
                        f.pid, f.pid_created, f.restore_autohide
                    );
                }
                Err(e) => {
                    let _ = writeln!(out, "  parse error: {e}");
                }
            }
        }
    }
}

fn opt(v: Option<u32>) -> String {
    v.map_or_else(|| "none".to_owned(), |v| v.to_string())
}

pub fn run() -> dbb_taskbar::Result<()> {
    // Release builds have no console of their own: print into the one that started us.
    os::attach_parent_console();
    let snapshot = os::snapshot()?;
    let path = state_path();
    let text = path
        .as_ref()
        .and_then(|p| match std::fs::read_to_string(p) {
            Ok(t) => Some(Ok(t)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => Some(Err(e.to_string())),
        });
    print!("{}", report(&snapshot, text, path.as_ref()));
    Ok(())
}

#[cfg(test)]
mod tests;
