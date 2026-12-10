//! `is_denied` and the rules are pure; the `[L]` tests read this PC's processes and end only the child they start.

use std::{
    os::windows::{io::AsRawHandle, process::CommandExt},
    process::{Child, Command},
    time::Instant,
};

use windows::Win32::{
    Foundation::{HANDLE, WAIT_OBJECT_0},
    System::Threading::{WaitForSingleObject, CREATE_NO_WINDOW, PROCESS_QUERY_LIMITED_INFORMATION},
};

use super::{
    deny::{allowed, Facts},
    read::{own_pid, session_of, Process},
    *,
};

/// Every name of §3.3.1.
const SPEC_NAMES: &[&str] = &[
    "System",
    "Idle",
    "Registry",
    "Memory Compression",
    "Secure System",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "LsaIso.exe",
    "svchost.exe",
    "fontdrvhost.exe",
    "dwm.exe",
    "LogonUI.exe",
    "userinit.exe",
    "sihost.exe",
    "ctfmon.exe",
    "conhost.exe",
    "ApplicationFrameHost.exe",
    "TextInputHost.exe",
    "ShellExperienceHost.exe",
    "StartMenuExperienceHost.exe",
    "SearchHost.exe",
    "explorer.exe",
    "dbb.exe",
    "dbb-shell.exe",
    "dbb-admin-helper.exe",
    "dbb-settings.exe",
];

#[test]
fn every_spec_name_is_denied_in_any_case() {
    for name in SPEC_NAMES {
        assert!(is_denied(name), "{name}");
        assert!(is_denied(&name.to_uppercase()), "{name} upper");
        assert!(is_denied(&name.to_lowercase()), "{name} lower");
    }
}

#[test]
fn a_path_counts_by_its_file_name() {
    assert!(is_denied("C:\\Windows\\EXPLORER.EXE"));
    assert!(is_denied("D:\\tools\\Svchost.exe"));
    assert!(!is_denied("C:\\Windows\\explorer.exe.bak"));
}

#[test]
fn ordinary_programs_are_allowed() {
    for name in [
        "notepad.exe",
        "chrome.exe",
        "Discord.exe",
        "ping.exe",
        "explorer",
        "",
    ] {
        assert!(!is_denied(name), "{name}");
    }
}

fn facts(pid: u32, image: &str) -> Facts<'_> {
    Facts {
        pid,
        own_pid: 1000,
        image,
        same_session: true,
        critical: Some(false),
    }
}

#[test]
fn rules_allow_an_ordinary_process() {
    assert!(allowed(&facts(4321, "notepad.exe")));
}

#[test]
fn rules_refuse_pids_zero_four_and_our_own() {
    for pid in [0, 4, 1000] {
        assert!(!allowed(&facts(pid, "notepad.exe")), "{pid}");
    }
}

#[test]
fn rules_refuse_other_sessions_and_critical_or_unknown() {
    assert!(!allowed(&Facts {
        same_session: false,
        ..facts(4321, "notepad.exe")
    }));
    assert!(!allowed(&Facts {
        critical: Some(true),
        ..facts(4321, "notepad.exe")
    }));
    assert!(!allowed(&Facts {
        critical: None,
        ..facts(4321, "notepad.exe")
    }));
}

#[test]
fn rules_refuse_a_denied_name_even_when_everything_else_passes() {
    assert!(!allowed(&facts(4321, "Explorer.EXE")));
}

#[test]
fn end_refuses_the_pids_it_never_ends() {
    assert_eq!(end(0, 0), Err(EndError::Denied));
    assert_eq!(end(4, 0), Err(EndError::Denied));
    assert_eq!(end(own_pid(), 0), Err(EndError::Denied));
}

#[test]
fn list_is_filtered_and_reads_memory() {
    let start = Instant::now();
    let procs = list();
    let took = start.elapsed();
    let own = own_pid();
    let session = session_of(own).expect("own session");
    assert!(!procs.is_empty());
    let (mut private, mut fallback, mut none, mut elevated, mut described) = (0, 0, 0, 0, 0);
    for p in &procs {
        assert!(p.pid != 0 && p.pid != 4 && p.pid != own, "{p:?}");
        assert!(!is_denied(&p.image), "{p:?}");
        // A process the other tests start and end meanwhile has no session to read any more: only a different one fails.
        assert!(session_of(p.pid).is_none_or(|s| s == session), "{p:?}");
        assert_ne!(p.created, 0, "{p:?}");
        elevated += usize::from(p.elevated);
        described += usize::from(p.description.is_some());
        let Ok(h) = Process::open(p.pid, PROCESS_QUERY_LIMITED_INFORMATION) else {
            continue;
        };
        match h.memory() {
            Some((_, true)) => private += 1,
            Some((_, false)) => fallback += 1,
            None => none += 1,
        }
    }
    println!(
        "list(): {} processes in {took:?}; private working set read for {private}, working-set \
         fallback {fallback}, no memory {none}; elevated {elevated}; with a description {described}",
        procs.len()
    );
    let second = Instant::now();
    let again = list();
    println!(
        "list() again (descriptions cached): {} processes in {:?}",
        again.len(),
        second.elapsed()
    );
}

/// A child of this test, ended when the guard drops so a failed assertion leaves nothing behind.
struct OwnChild(Child);

impl Drop for OwnChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn end_refuses_a_wrong_creation_time_then_ends_the_child() {
    let ping = format!(
        "{}\\PING.EXE",
        crate::run::system_dir().expect("system dir")
    );
    let child = Command::new(ping)
        .args(["-n", "30", "127.0.0.1"])
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .expect("spawn ping");
    let mut child = OwnChild(child);
    let pid = child.0.id();
    let found = list()
        .into_iter()
        .find(|p| p.pid == pid)
        .expect("the child is listed");
    assert!(found.image.eq_ignore_ascii_case("ping.exe"), "{found:?}");
    assert!(!found.elevated);

    assert_eq!(end(pid, found.created + 1), Err(EndError::Gone));
    assert!(
        child.0.try_wait().expect("try_wait").is_none(),
        "child must still run"
    );

    assert_eq!(end(pid, found.created), Ok(()));
    let handle = HANDLE(child.0.as_raw_handle());
    // SAFETY: the child handle is open (the guard owns the `Child`).
    let waited = unsafe { WaitForSingleObject(handle, 2000) };
    assert_eq!(waited, WAIT_OBJECT_0, "child must be gone within 2 s");
    let status = child.0.wait().expect("wait");
    assert_eq!(status.code(), Some(1));
    // A process that is gone is gone, whatever the creation time.
    assert_eq!(end(pid, found.created), Err(EndError::Gone));
}

#[test]
fn an_exited_process_whose_handle_lives_on_is_not_listed() {
    let ping = format!(
        "{}\\PING.EXE",
        crate::run::system_dir().expect("system dir")
    );
    let child = Command::new(ping)
        .args(["-n", "30", "127.0.0.1"])
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .expect("spawn ping");
    let mut child = OwnChild(child);
    let pid = child.0.id();
    let (own, session) = (own_pid(), session_of(own_pid()).expect("own session"));
    assert!(
        info(pid, own, session, "PING.EXE".to_owned()).is_some(),
        "a running child is listed"
    );
    // The `Child` keeps its handle open, so the snapshot still names the process after it exited.
    child.0.kill().expect("kill");
    let handle = HANDLE(child.0.as_raw_handle());
    // SAFETY: the child handle is open (the guard owns the `Child`).
    assert_eq!(unsafe { WaitForSingleObject(handle, 2000) }, WAIT_OBJECT_0);
    assert!(
        info(pid, own, session, "PING.EXE".to_owned()).is_none(),
        "an exited process is not listed"
    );
    assert!(list().iter().all(|p| p.pid != pid));
}

#[test]
fn a_session_counts_only_when_ours_is_known() {
    assert!(same_session(Some(1), Some(1)));
    assert!(!same_session(Some(2), Some(1)));
    assert!(!same_session(None, Some(1)));
    assert!(
        !same_session(None, None),
        "two unreadable sessions are not the same"
    );
    assert!(!same_session(Some(1), None));
}
