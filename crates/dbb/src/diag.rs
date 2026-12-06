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

    let _ = writeln!(
        out,
        "shell: pid {} (desktop window hwnd {:#x})",
        opt(s.shell_pid),
        s.shell_hwnd
    );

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

    let _ = writeln!(
        out,
        "ABM_GETSTATE: {:#x} (auto-hide {})",
        s.abm_state,
        if s.abm_state & 1 != 0 { "on" } else { "off" }
    );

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

    let _ = writeln!(
        out,
        "instance running: {}",
        if s.instance_running { "yes" } else { "no" }
    );
    out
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
mod tests {
    use super::*;
    use dbb_taskbar::os::{MonitorInfo, TaskbarInfo, WindowsVersion};

    fn sample() -> Snapshot {
        let r = Rect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        Snapshot {
            version: Some(WindowsVersion {
                major: 10,
                minor: 0,
                build: 26300,
            }),
            shell_hwnd: 0x10,
            shell_pid: Some(100),
            taskbars: vec![TaskbarInfo {
                hwnd: 0x20,
                class: "Shell_TrayWnd".into(),
                title: String::new(),
                pid: 100,
                tid: 7,
                visible: true,
                rect: Rect { top: 1032, ..r },
                rejected: None,
            }],
            abm_state: 0,
            monitors: vec![MonitorInfo {
                primary: true,
                device: "\\\\.\\DISPLAY1".into(),
                rc_monitor: r,
                rc_work: Rect { bottom: 1032, ..r },
            }],
            foreground: None,
            instance_running: false,
        }
    }

    #[test]
    fn report_lists_every_item_of_section_10() {
        let text = report(&sample(), None, None);
        for needle in [
            "windows: 10.0.26300 (meets",
            "shell: pid 100",
            "hwnd 0x20 class Shell_TrayWnd title \"\" pid 100 tid 7 visible true",
            "ABM_GETSTATE: 0x0 (auto-hide off)",
            "rcMonitor (0, 0, 1920, 1080) 1920x1080 rcWork (0, 0, 1920, 1032) 1920x1032",
            "foreground: none",
            "state file: absent",
            "instance running: no",
        ] {
            assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
        }
    }

    #[test]
    fn below_floor_and_state_file_are_shown() {
        let mut s = sample();
        s.version = Some(WindowsVersion {
            major: 10,
            minor: 0,
            build: 22631,
        });
        s.instance_running = true;
        let state = "format=1\npid=5\npid_created=9\nrestore_autohide=1\n".to_owned();
        let text = report(&s, Some(Ok(state)), None);
        assert!(text.contains("BELOW the floor"));
        assert!(text.contains("parsed: pid 5 pid_created 9 restore_autohide true"));
        assert!(text.contains("instance running: yes"));
        let bad = report(&s, Some(Ok("garbage".into())), None);
        assert!(bad.contains("parse error"));
    }
}
