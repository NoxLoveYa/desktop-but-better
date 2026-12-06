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
