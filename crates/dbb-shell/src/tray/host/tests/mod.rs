use super::*;
use std::sync::{Mutex, MutexGuard};

use dbb_win::tray::policy;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::IsWindow;

mod diag;
mod forward;
mod observed;
mod refusals;
mod restore;
mod settle;
mod steps;
mod taskbar_pos;
mod window;

/// The host's window, model and a few statics belong to the one host a process runs: the tests that make a window run one
/// at a time.
static ONE_HOST: Mutex<()> = Mutex::new(());

pub(in crate::tray::host) fn one_host() -> MutexGuard<'static, ()> {
    ONE_HOST.lock().unwrap_or_else(|p| p.into_inner())
}

/// Waits for the window of `host` (the thread makes it after `spawn` returned).
pub(in crate::tray::host) fn window_of(host: &HostHandle) -> HWND {
    let until = Instant::now() + Duration::from_secs(5);
    while host.hwnd() == 0 {
        assert!(Instant::now() < until, "the host made no window");
        std::thread::sleep(Duration::from_millis(2));
    }
    hwnd_of(host.hwnd())
}

pub(in crate::tray::host) fn isolated(tag: &str) -> Options {
    Options {
        isolated_class: Some(format!("dbb_tray_host_test_{tag}_{}", std::process::id())),
        ..Options::default()
    }
}

fn send_copydata(to: HWND, dw: usize, bytes: &[u8]) -> isize {
    use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
    let cds = COPYDATASTRUCT {
        dwData: dw,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as *mut c_void,
    };
    // SAFETY: `cds` and `bytes` outlive the call; `SendMessage` returns after the window procedure has run.
    unsafe {
        SendMessageW(
            to,
            policy::WM_COPYDATA,
            Some(WPARAM(0x1234)),
            Some(LPARAM(&cds as *const _ as isize)),
        )
    }
    .0
}
