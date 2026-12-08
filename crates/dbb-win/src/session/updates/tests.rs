//! The live test only reads: the Windows Update Agent flag and the service state (`QueryServiceStatusEx`).

use std::time::Instant;

use windows::{
    core::w,
    Win32::System::Services::{
        CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx, SC_MANAGER_CONNECT,
        SC_STATUS_PROCESS_INFO, SERVICE_QUERY_STATUS, SERVICE_STATUS_PROCESS,
    },
};

use super::reboot_required;

/// The `wuauserv` state number (1 stopped, 2 start pending, 4 running, ...), read only; `None` if it cannot be read.
fn wuauserv_state() -> Option<u32> {
    // SAFETY: plain read-only service control calls; every handle is closed, and the buffer is a whole
    // `SERVICE_STATUS_PROCESS`.
    unsafe {
        let scm = OpenSCManagerW(None, None, SC_MANAGER_CONNECT).ok()?;
        let svc = OpenServiceW(scm, w!("wuauserv"), SERVICE_QUERY_STATUS);
        let state = svc.as_ref().ok().and_then(|&svc| {
            let mut status = SERVICE_STATUS_PROCESS::default();
            let mut needed = 0u32;
            let bytes = std::slice::from_raw_parts_mut(
                (&raw mut status).cast::<u8>(),
                size_of::<SERVICE_STATUS_PROCESS>(),
            );
            QueryServiceStatusEx(svc, SC_STATUS_PROCESS_INFO, Some(bytes), &mut needed).ok()?;
            Some(status.dwCurrentState.0)
        });
        if let Ok(svc) = svc {
            let _ = CloseServiceHandle(svc);
        }
        let _ = CloseServiceHandle(scm);
        state
    }
}

/// Run with `--ignored --nocapture`: prints the flag, the cold and warm times and the service state before and after.
#[test]
#[ignore = "reads Windows Update state"]
fn live_reboot_required() {
    println!("wuauserv before = {:?}", wuauserv_state());
    let t = Instant::now();
    let cold = reboot_required();
    println!("cold: {cold:?} in {} ms", t.elapsed().as_millis());
    println!("wuauserv after = {:?}", wuauserv_state());
    let t = Instant::now();
    let warm = reboot_required();
    println!("warm: {warm:?} in {} ms", t.elapsed().as_millis());
}
