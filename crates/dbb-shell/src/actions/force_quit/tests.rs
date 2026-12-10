use super::*;

fn p(pid: u32, image: &str) -> Proc {
    Proc {
        pid,
        image: Some(image.into()),
    }
}

fn plain(pid: u32, image: &str) -> Owner {
    Owner {
        window: p(pid, image),
        children: Vec::new(),
    }
}

#[test]
fn every_process_that_owns_a_window_dies_once() {
    let owners = [
        plain(100, r"C:\n\notes.exe"),
        plain(100, r"C:\n\notes.exe"),
        plain(200, r"C:\n\helper.exe"),
    ];
    assert_eq!(kill_set(&owners, 1), [100, 200]);
    assert!(kill_set(&[], 1).is_empty());
}

#[test]
fn a_frames_content_stands_for_its_window_and_a_plain_window_for_itself() {
    let frame = Owner {
        window: p(50, r"C:\Windows\System32\ApplicationFrameHost.exe"),
        children: vec![p(60, r"C:\apps\calc.exe")],
    };
    assert_eq!(owner_pids(&frame), [60]);
    assert_eq!(owner_pids(&plain(100, r"C:\n\notes.exe")), [100]);
}

#[test]
fn our_processes_and_explorer_never_die() {
    let owners = [
        plain(5, r"C:\dbb\dbb-shell.exe"),
        plain(6, r"C:\dbb\DBB-Settings.exe"),
        plain(7, r"C:\dbb\dbb.exe"),
        plain(8, r"C:\Windows\Explorer.EXE"),
        plain(9, r"C:\other\whatever.exe"),
        plain(10, r"C:\other\ours.exe"),
    ];
    assert_eq!(kill_set(&owners, 10), [9]);
}

#[test]
fn an_unreadable_image_or_a_system_pid_is_left_alone() {
    let unknown = Owner {
        window: Proc {
            pid: 300,
            image: None,
        },
        children: Vec::new(),
    };
    assert!(kill_set(&[unknown, plain(0, r"C:\a.exe"), plain(4, r"C:\a.exe")], 1).is_empty());
}

#[test]
fn a_packaged_app_dies_by_its_own_process_not_the_frame_host() {
    let frame = Owner {
        window: p(50, r"C:\Windows\System32\ApplicationFrameHost.exe"),
        children: vec![
            p(51, r"C:\Program Files\WindowsApps\Pkg\app.exe"),
            p(50, r"C:\Windows\System32\ApplicationFrameHost.exe"),
        ],
    };
    assert_eq!(kill_set(&[frame], 1), [51]);
    // A frame without a child process of its own kills nothing.
    let empty = Owner {
        window: p(50, r"C:\Windows\System32\applicationframehost.exe"),
        children: Vec::new(),
    };
    assert!(kill_set(&[empty], 1).is_empty());
    // The children of a frame host window are protected like any other process.
    let ours = Owner {
        window: p(50, r"C:\Windows\System32\ApplicationFrameHost.exe"),
        children: vec![p(7, r"C:\dbb\dbb-shell.exe")],
    };
    assert!(kill_set(&[ours], 1).is_empty());
}

#[test]
fn explorer_is_recognised_by_aumid_or_image() {
    assert!(is_explorer_app(Some("Microsoft.Windows.Explorer"), None));
    assert!(is_explorer_app(None, Some(r"C:\Windows\explorer.exe")));
    assert!(!is_explorer_app(Some("Foo.Bar"), Some(r"C:\n\notes.exe")));
    assert!(!is_explorer_app(None, None));
}

#[test]
fn a_dead_window_has_no_owner() {
    assert!(owner_of(1).is_none());
}
