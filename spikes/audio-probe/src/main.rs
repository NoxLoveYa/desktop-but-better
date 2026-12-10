//! Spike WP0 of docs/audio-items.md: what the owner's audio endpoints look like to Core Audio.
//!
//! `audio-probe` (no arguments) is read-only: it dumps every endpoint of both flows in every state, the audio sessions
//! of the active ones, and whether `IPolicyConfig` can be created (class and interface cast only, no method call).
//!
//! `audio-probe --switch <endpoint id>` calls `SetDefaultEndpoint` for console and multimedia, times the
//! `OnDefaultDeviceChanged` event, then puts the old defaults back. It changes the system's default device: run it
//! only with the owner's OK for that run.

mod dump;
mod policy;
mod props;
mod sessions;
mod switch;

use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // SAFETY: balanced by `CoUninitialize` below; nothing COM-related outlives `run`.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let code = match args.as_slice() {
        [] => dump::run(),
        [flag, id] if flag == "--switch" => switch::run(id),
        _ => {
            eprintln!("usage: audio-probe [--switch <endpoint id>]");
            2
        }
    };
    if com {
        // SAFETY: balances the successful `CoInitializeEx`.
        unsafe { CoUninitialize() };
    }
    std::process::exit(code);
}
