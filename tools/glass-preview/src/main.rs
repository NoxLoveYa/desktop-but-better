//! glass-preview: a Liquid Glass bubble floating on the real desktop (refracting what is
//! behind it) plus an egui control panel with every shader parameter.
//!
//! ```text
//! cargo run -p glass-preview
//! cargo run -p glass-preview -- --snapshot out/snapshot.png
//! ```
//!
//! The backdrop is a snapshot of the desktop (default: no window ever has a display
//! affinity). A drop re-grabs everything except the bubble's own rect, with the bubble still
//! on screen (no flicker). The hotkey, the button and a monitor change run a clean refresh:
//! the bubble is cloaked for about one display frame, the new frame is presented, then it is
//! uncloaked. "Live backdrop" is an opt-in mode that keeps a capture session running and
//! excludes the bubble from capture (`WDA_EXCLUDEFROMCAPTURE`).
//!
//! Options (all optional, see README.md):
//!   --snapshot PATH     self-test: grab, render, prove the backdrop has no bubble in it, write PNGs, exit
//!   --drop-test         self-test: 30 simulated drops, per-frame log, cache purity, visible-gap measurement
//!   --drop-runs N       drops in the drop test (default 30)
//!   --drop-style S      around (default), clean or legacy: which refresh a drop runs in the drop test
//!   --settings PATH     load this settings file instead of settings.json
//!   --centre X,Y        bubble centre in virtual-desktop pixels (default: primary monitor centre)
//!   --live              start in live backdrop mode (sets the display affinity)
//!   --no-exclude        with --live: do not set the display affinity (dev control test)
//!   --hide-method M     cloak (default) or hide: how the bubble leaves the screen for a clean refresh
//!   --flushes N         clean refresh: DWM frames to wait after hiding (default 1)
//!   --refresh-runs N    refreshes per hide method in the self-test (default 5)

// `log` first: its macros (`outln!`, `errln!`) are used by every module below.
#[macro_use]
mod log;
mod app;
mod capture;
mod cli;
mod click_check;
mod demo;
mod gfx;
mod hit_test;
mod input_window;
mod panel;
mod pixels;
mod report;
mod running;
mod scheme;
mod settings;
mod shape;
mod win;

use std::{process::ExitCode, sync::atomic::Ordering};

use app::{App, UserEvent};
// `log.rs` reaches the stamp as `crate::utc_stamp`.
use report::utc_stamp;
use running::SNAPSHOT_FAILED;
use winit::event_loop::EventLoop;

fn main() -> ExitCode {
    log::install_panic_hook();
    win::make_dpi_aware();
    let args = match cli::parse_args() {
        Ok(a) => a,
        Err(e) => {
            errln!("error: {e}");
            log::exit_reason(&format!("bad command line: {e}"));
            return ExitCode::FAILURE;
        }
    };
    let event_loop = match EventLoop::<UserEvent>::with_user_event().build() {
        Ok(l) => l,
        Err(e) => {
            errln!("error: event loop: {e}");
            log::exit_reason(&format!("the event loop could not start: {e}"));
            return ExitCode::FAILURE;
        }
    };
    let proxy = event_loop.create_proxy();
    let mut app = App::new(args, proxy);
    if let Err(e) = event_loop.run_app(&mut app) {
        errln!("error: {e}");
        log::exit_reason(&format!("the event loop failed: {e}"));
        return ExitCode::FAILURE;
    }
    // `app` drops here, which stops any capture session.
    let failure = app.failure.take();
    drop(app);
    match failure {
        Some(msg) => {
            errln!("error: {msg}");
            ExitCode::FAILURE
        }
        None if SNAPSHOT_FAILED.load(Ordering::SeqCst) => {
            log::exit_reason("a self-test check failed (exit code 1)");
            ExitCode::FAILURE
        }
        None => ExitCode::SUCCESS,
    }
}
