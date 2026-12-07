//! dbb-admin-helper.exe (docs/window-switching.md 2.8). Without a console: the Task Scheduler starts it with `--serve`, the
//! settings window's elevated run with `--install --sid <SID>` or `--uninstall`. Anything else exits with a usage error.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod ops;
#[cfg(windows)]
mod run;

#[cfg(windows)]
use windows::Win32::System::LibraryLoader::{
    SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

#[cfg(windows)]
fn main() {
    // First statement, before anything can load a library: from now on a DLL is found in System32 only, never next to the
    // program or in the current folder (the program may start from a folder the user can write). The link flag
    // `/DEPENDENTLOADFLAG:0x800` (build.rs) does the same for the libraries the loader brings in before `main` runs.
    // SAFETY: a plain call with a documented flag.
    if unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) }.is_err() {
        std::process::exit(1);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(run::run(&args));
}

#[cfg(not(windows))]
fn main() {
    eprintln!("dbb-admin-helper runs on Windows only");
    std::process::exit(2);
}
