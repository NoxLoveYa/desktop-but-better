//! Prints the user's input methods and the layout of the foreground app (`dbb_win::keyboard`). Reads only: it creates
//! no visible window, switches no layout, sends no input and takes no foreground.
//!
//! `cargo run -p dbb-win --example keyboard-dump -- --list`: prints the list, what the bar would show and the read
//! costs, then ends.
//!
//! `cargo run -p dbb-win --example keyboard-dump -- [seconds]`: also follows the worker: one line for each change of
//! the list and each time the language bar says a layout changed, with the foreground app's layout read right after.
//! `seconds`: how long to run (default 20, `0` = until Ctrl+C). It prints nothing while nothing changes. It has no
//! foreground hook of its own (that is the shell's): switch layouts in an app, or change the list in Settings.
#![cfg(windows)]

use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

use dbb_win::keyboard::{self, Change, Kind, State};
use dbb_win::windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use dbb_win::windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

fn kind_text(kind: Kind) -> &'static str {
    match kind {
        Kind::Layout => "layout",
        Kind::Tip => "tip",
    }
}

fn print_state(state: &State) {
    println!(
        "{} entries ({}), input mode: {}; the item is {}",
        state.entries.len(),
        if state.tsf {
            "TSF"
        } else {
            "fallback: GetKeyboardLayoutList, no IMEs"
        },
        if state.per_window {
            "per window"
        } else {
            "global"
        },
        if state.shown() { "shown" } else { "hidden" }
    );
    for (i, e) in state.entries.iter().enumerate() {
        println!(
            "  #{i:<2} {:<6} {:<7} {:#06x} hkl {:#010x}  {} / {}",
            e.code,
            kind_text(e.kind),
            e.langid,
            e.hkl,
            e.language,
            e.name
        );
    }
}

/// The layout of the foreground window, the way the bar reads it (`fg` is not filtered for our own windows here: this
/// process has none).
fn print_current(state: &State) {
    // SAFETY: a plain call.
    let fg = unsafe { GetForegroundWindow() };
    match keyboard::current(fg) {
        Some(hkl) => println!(
            "  foreground {:#x}: hkl {hkl:#010x} -> {} (entry {:?})",
            fg.0 as isize,
            state.code_of(hkl),
            keyboard::match_entry(&state.entries, hkl)
        ),
        None => println!("  foreground {:#x}: no layout readable", fg.0 as isize),
    }
}

fn list() {
    // SAFETY: first COM call of this thread.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let mut state = State::default();
    for round in ["cold", "warm"] {
        let t = Instant::now();
        state = keyboard::read_list();
        println!(
            "read {round}: {} us (budget 5000 us)",
            t.elapsed().as_micros()
        );
    }
    print_state(&state);
    print_current(&state);
    let installed = keyboard::installed();
    println!(
        "GetKeyboardLayoutList: {}",
        installed
            .iter()
            .map(|h| format!("{h:#010x}"))
            .collect::<Vec<_>>()
            .join(" ")
    );
}

fn follow(seconds: u64) {
    let (wake, woken) = channel();
    keyboard::start(move |change| {
        let _ = wake.send(change);
    })
    .expect("the keyboard worker starts");
    let begun = Instant::now();
    let end = (seconds > 0).then(|| begun + Duration::from_secs(seconds));
    println!(
        "keyboard-dump: running {}",
        if seconds > 0 {
            format!("{seconds} s")
        } else {
            "until Ctrl+C".into()
        }
    );
    loop {
        let wait = end.map_or(Duration::from_secs(3600), |e| {
            e.saturating_duration_since(Instant::now())
        });
        let change = match woken.recv_timeout(wait) {
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) if end.is_some() => break,
            Err(RecvTimeoutError::Timeout) => continue,
            Ok(change) => change,
        };
        let t = begun.elapsed().as_secs_f32();
        let state = keyboard::state();
        match change {
            Change::List => {
                println!("+{t:6.2}s list changed:");
                print_state(&state);
            }
            Change::Layout => println!("+{t:6.2}s language bar: a layout changed"),
        }
        print_current(&state);
    }
    keyboard::stop();
    println!(
        "keyboard-dump: done after {:.1} s",
        begun.elapsed().as_secs_f32()
    );
}

fn main() {
    let mut seconds = 20_u64;
    let mut list_only = false;
    for arg in std::env::args().skip(1) {
        match arg.parse() {
            Ok(n) => seconds = n,
            Err(_) => list_only |= arg == "--list",
        }
    }
    if list_only {
        list();
    } else {
        follow(seconds);
    }
}
