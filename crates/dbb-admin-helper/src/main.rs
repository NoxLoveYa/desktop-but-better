//! dbb-admin-helper.exe (docs/window-switching.md 2.8). Without a console: the Task Scheduler starts it with `--serve`, the
//! settings window's elevated run with `--install --sid <SID>` or `--uninstall`. Anything else exits with a usage error.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod ops;
#[cfg(windows)]
mod run;

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(run::run(&args));
}

#[cfg(not(windows))]
fn main() {
    eprintln!("dbb-admin-helper runs on Windows only");
    std::process::exit(2);
}
