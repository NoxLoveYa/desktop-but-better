//! Live diagnostics against the real explorer (ignored: `cargo test -p dbb-shell diag -- --ignored --nocapture`). They send
//! only `NIM_MODIFY` probes that change nothing (no tip, no icon) to explorer's own `Shell_TrayWnd`.

use super::*;
use dbb_win::tray::payload::synth::{build, Spec};
use dbb_win::tray::payload::{NIF_STATE, NIM_MODIFY};
use windows::core::w;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, SendMessageTimeoutW, HWND_MESSAGE, SMTO_ABORTIFHUNG,
    WINDOW_EX_STYLE, WS_POPUP,
};

/// One probe to explorer's window `to`, as the host sends it; explorer's reply (`None`: no answer in 2 s).
fn ask(to: isize, from: isize, spec: &Spec) -> Option<isize> {
    let bytes = build(spec);
    let cds = COPYDATASTRUCT {
        dwData: DW_DATA_TRAY,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as *mut c_void,
    };
    let mut result = 0usize;
    // SAFETY: `cds` and `bytes` outlive the synchronous send; `result` too.
    let r = unsafe {
        SendMessageTimeoutW(
            hwnd_of(to),
            policy::WM_COPYDATA,
            WPARAM(from as usize),
            LPARAM(&cds as *const _ as isize),
            SMTO_ABORTIFHUNG,
            2000,
            Some(&mut result),
        )
    };
    (r.0 != 0).then_some(result as isize)
}

fn probe(hwnd: isize, uid: u32, flags: u32) -> Spec {
    Spec {
        message: NIM_MODIFY,
        hwnd,
        uid,
        flags,
        callback_msg: 0,
        hicon: 0,
        tip: String::new(),
        ..Spec::default()
    }
}

/// The three probes of the brief for Spotify's icon (hwnd in `DBB_DIAG_HWND`, hex, required; uid 0).
#[test]
#[ignore = "talks to the real explorer and needs the owner's Spotify"]
fn diag_probe_replies() {
    let Some(spotify) = std::env::var("DBB_DIAG_HWND")
        .ok()
        .and_then(|v| isize::from_str_radix(v.trim_start_matches("0x"), 16).ok())
    else {
        println!("DBB_DIAG_HWND (Spotify's window, hex) is not set: stop");
        return;
    };
    // SAFETY: `IsWindow` accepts any handle value.
    let alive = unsafe { IsWindow(Some(hwnd_of(spotify))) }.as_bool();
    let pid = pid_of(spotify);
    let exe = crate::tray::exe_of_pid(pid).unwrap_or_default();
    println!("spotify window {spotify:#x}: IsWindow {alive}, pid {pid}, exe {exe}");
    if !alive || !exe.to_lowercase().ends_with("spotify.exe") {
        println!("not Spotify's window: stop");
        return;
    }
    let (explorer, epid) = crate::tray::host::explorer::find_explorer_tray(0).expect("explorer");
    println!(
        "explorer tray window {explorer:#x}, pid {epid} (first_tray {:#x})",
        crate::tray::host::explorer::first_tray()
    );

    // A fresh window of ours: no icon was ever added for it.
    // SAFETY: a message-only window of the STATIC class, destroyed below.
    let ours = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!(""),
            WS_POPUP,
            0,
            0,
            1,
            1,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )
    }
    .expect("a window");
    let ours_raw = raw(ours);

    let a = ask(explorer, spotify, &probe(spotify, 0, 0));
    let b = ask(explorer, spotify, &probe(spotify, 0, NIF_STATE));
    let c = ask(explorer, ours_raw, &probe(ours_raw, 12345, NIF_STATE));
    let a2 = ask(explorer, ours_raw, &probe(ours_raw, 12345, 0));
    println!("(a) uFlags 0, Spotify uid 0                 -> {a:?}");
    println!("(b) NIF_STATE mask 0, Spotify uid 0         -> {b:?}");
    println!("(c) NIF_STATE mask 0, ours {ours_raw:#x} uid 12345 -> {c:?}");
    println!("(a') uFlags 0, ours uid 12345 (control)     -> {a2:?}");
    // SAFETY: our own window.
    let _ = unsafe { DestroyWindow(ours) };
}
