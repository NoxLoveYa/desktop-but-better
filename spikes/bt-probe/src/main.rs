//! bt-probe (spike S2, docs/status-items-extra.md 5.1 to 5.4 and 8): Bluetooth radio, the paired-device
//! watcher's cost, battery sources, and the KS reconnect for audio devices.
//!
//!   bt-probe radios                   adapter, radios, access status, state (read only)
//!   bt-probe radio on|off             sets the radio state (changes the system)
//!   bt-probe watch [minutes] [--spec] the paired-device watcher (--spec: the literal AQS of docs 5.2, may scan): every raw event, a count per minute (default 10)
//!   bt-probe pairs [--spec]           one-shot paired-device lists with several AQS forms and their timing (read only)
//!   bt-probe battery                  per connected device: the battery property on each devnode, cached GATT level
//!   bt-probe connect <name>           reconnects a paired audio device through KSPROPSETID_BtAudio
//!   bt-probe disconnect <name>        disconnects it the same way
//!
//! No window, no input. `radios` and `battery` only read; `radio`, `connect` and `disconnect` change state.

#[macro_use]
mod clock;
mod audio;
mod battery;
mod devices;
mod pairs;
mod props;
mod radios;
mod watch;

use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

const USAGE: &str = "usage: bt-probe radios | radio on|off | watch [minutes] [--spec] | pairs [--spec] | battery | connect <name> | disconnect <name>";

/// The first numeric argument after `watch`, else 10.
fn minutes(args: &[String]) -> u64 {
    args.iter()
        .skip(1)
        .find_map(|a| a.parse().ok())
        .unwrap_or(10)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // SAFETY: first COM call of the main thread; MTA so `.join()` on async operations may block here.
    if let Err(e) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok() {
        eprintln!("error: CoInitializeEx: {e}");
        std::process::exit(1);
    }
    let arg = |i: usize| args.get(i).map(String::as_str);
    let result = match (arg(0), arg(1)) {
        (Some("radios"), _) => radios::run_list(),
        (Some("radio"), Some("on")) => radios::run_set(true),
        (Some("radio"), Some("off")) => radios::run_set(false),
        (Some("watch"), _) => watch::run(minutes(&args), args.iter().any(|a| a == "--spec")),
        (Some("battery"), _) => battery::run(),
        (Some("pairs"), flag) => pairs::run(flag == Some("--spec")),
        (Some("connect"), Some(name)) => audio::run(name, true),
        (Some("disconnect"), Some(name)) => audio::run(name, false),
        _ => Err(USAGE.into()),
    };
    if let Err(e) = result {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
