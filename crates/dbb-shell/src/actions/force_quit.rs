//! "Force quit" (Windows 11's "End task"): which processes die, and how.
//!
//! The rule ([`kill_set`], pure): every process that owns one of the app's windows, except our own processes (this one
//! and any `dbb*.exe` image), `explorer.exe`, and anything whose image cannot be read (we cannot tell what it is). A
//! packaged app's window belongs to `ApplicationFrameHost.exe` (the frame), which is never killed: the processes of the
//! frame's child windows (the app's own `CoreWindow`) are killed instead. `perform` reads the system, then calls
//! `TerminateProcess` (asynchronous: nothing waits for the process to go). Access denied (an elevated app, UIPI) is
//! logged and nothing else happens.

use windows::{
    core::BOOL,
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM},
        System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE},
        UI::WindowsAndMessaging::{EnumChildWindows, IsWindow},
    },
};

use crate::apps::{identity, AppId};

/// Image names (lower case) never killed, whatever window they own.
const PROTECTED: [&str; 4] = [
    "dbb.exe",
    "dbb-shell.exe",
    "dbb-settings.exe",
    "explorer.exe",
];
/// The frame host of packaged apps: never killed itself; its child windows' processes are the app.
const FRAME_HOST: &str = "applicationframehost.exe";

/// A process and its image path, when it could be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    pub image: Option<String>,
}

/// The process of a top-level window of the app, and the processes of that window's child windows (only filled for the
/// frame host).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner {
    pub window: Proc,
    pub children: Vec<Proc>,
}

/// The file name of an image path, lower case.
fn file_name(image: &str) -> String {
    image
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(image)
        .to_lowercase()
}

fn is_frame_host(p: &Proc) -> bool {
    p.image
        .as_deref()
        .is_some_and(|i| file_name(i) == FRAME_HOST)
}

/// May `p` be killed? Not ourselves, not a system pid, not a protected image, not an unknown image.
fn killable(p: &Proc, own_pid: u32) -> bool {
    if p.pid <= 4 || p.pid == own_pid {
        return false;
    }
    match p.image.as_deref() {
        Some(image) => {
            let name = file_name(image);
            name != FRAME_HOST && !PROTECTED.contains(&name.as_str())
        }
        None => false,
    }
}

/// The pids to terminate for the windows of an app, each once, in window order.
pub fn kill_set(owners: &[Owner], own_pid: u32) -> Vec<u32> {
    let mut pids = Vec::new();
    for o in owners {
        let procs: &[Proc] = if is_frame_host(&o.window) {
            &o.children
        } else {
            std::slice::from_ref(&o.window)
        };
        for p in procs.iter().filter(|p| killable(p, own_pid)) {
            if !pids.contains(&p.pid) {
                pids.push(p.pid);
            }
        }
    }
    pids
}

/// Does the app (by its AUMID and image) stand for File Explorer? The row is hidden for it.
pub fn is_explorer_app(aumid: Option<&str>, image_path: Option<&str>) -> bool {
    aumid.is_some_and(|a| a.eq_ignore_ascii_case(crate::apps::EXPLORER_AUMID))
        || image_path.is_some_and(AppId::is_explorer_image)
}

fn hwnd(h: isize) -> HWND {
    HWND(h as *mut _)
}

fn proc_of(pid: u32) -> Proc {
    Proc {
        pid,
        image: identity::image_path(pid),
    }
}

/// The distinct processes (other than `skip`) that own a child window of `parent`.
fn child_procs(parent: HWND, skip: u32) -> Vec<Proc> {
    unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: `lp` is the `&mut Vec<u32>` of `child_procs`, alive for the whole call.
        let pids = unsafe { &mut *(lp.0 as *mut Vec<u32>) };
        let pid = identity::process_id(h);
        if pid != 0 && !pids.contains(&pid) {
            pids.push(pid);
        }
        BOOL(1)
    }
    let mut pids: Vec<u32> = Vec::new();
    // SAFETY: the callback only pushes into `pids`, which outlives the call.
    let _ = unsafe {
        EnumChildWindows(
            Some(parent),
            Some(collect),
            LPARAM(&mut pids as *mut Vec<u32> as isize),
        )
    };
    pids.into_iter()
        .filter(|p| *p != skip)
        .map(proc_of)
        .collect()
}

fn owner_of(h: isize) -> Option<Owner> {
    let w = hwnd(h);
    // SAFETY: a plain call with a handle by value.
    if !unsafe { IsWindow(Some(w)) }.as_bool() {
        return None;
    }
    let pid = identity::process_id(w);
    if pid == 0 {
        return None;
    }
    let window = proc_of(pid);
    let children = if is_frame_host(&window) {
        child_procs(w, pid)
    } else {
        Vec::new()
    };
    Some(Owner { window, children })
}

/// `TerminateProcess` on `pid`; failures (access denied for an elevated app, a process already gone) are logged.
fn terminate(pid: u32) {
    // SAFETY: the handle is closed before returning; `TerminateProcess` does not wait for the process.
    unsafe {
        let process = match OpenProcess(PROCESS_TERMINATE, false, pid) {
            Ok(p) => p,
            Err(e) => {
                log::warn!("force quit: cannot open process {pid} (elevated app?): {e}");
                return;
            }
        };
        match TerminateProcess(process, 1) {
            Ok(()) => log::info!("force quit: terminated process {pid}"),
            Err(e) => log::warn!("force quit: cannot terminate process {pid}: {e}"),
        }
        let _ = CloseHandle(process);
    }
}

/// Force-quits the app that owns the windows `hwnds`. Reads processes and terminates them; call it off the UI thread.
pub fn perform(hwnds: &[isize]) {
    let owners: Vec<Owner> = hwnds.iter().filter_map(|h| owner_of(*h)).collect();
    let pids = kill_set(&owners, std::process::id());
    if pids.is_empty() {
        log::info!(
            "force quit: no process to terminate for {} window(s)",
            hwnds.len()
        );
    }
    for pid in pids {
        terminate(pid);
    }
}

#[cfg(test)]
mod tests {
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
}
