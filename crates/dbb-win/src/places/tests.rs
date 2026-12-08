use std::collections::HashSet;
use std::time::Instant;

use super::{parse, read, Source, SPECS};

#[test]
fn ids_are_unique_and_words_are_lower_case() {
    let mut seen = HashSet::new();
    for spec in &SPECS {
        assert!(seen.insert(spec.id), "{} twice", spec.id);
        assert!(!spec.english.is_empty());
        for word in spec.words {
            assert_eq!(*word, word.to_lowercase(), "{}", spec.id);
        }
    }
}

#[test]
fn the_two_system_places_are_shell_names() {
    let system: Vec<&str> = SPECS
        .iter()
        .filter(|s| matches!(s.source, Source::Shell { .. }))
        .map(|s| s.id)
        .collect();
    assert_eq!(system, ["recycle-bin", "this-pc"]);
}

#[test]
fn network_and_control_panel_are_not_places() {
    assert_eq!(SPECS.len(), 9);
    for id in ["network", "control-panel"] {
        assert!(SPECS.iter().all(|s| s.id != id), "{id}");
    }
}

/// Live (reads the shell; opens nothing): `cargo test -p dbb-win places -- --ignored --nocapture`.
#[test]
#[ignore = "reads the live shell; prints names and milliseconds"]
fn live_places_resolve() {
    let started = Instant::now();
    let places = read();
    println!("places: {} read in {:?}", places.len(), started.elapsed());
    for p in &places {
        println!(
            "  {:<13} {:<24} system={} open={}",
            p.id, p.name, p.system, p.open
        );
    }
    assert!(places.iter().any(|p| p.id == "recycle-bin"));
    assert!(places.iter().any(|p| p.id == "this-pc"));
    // The icon worker turns `open` into an item the same way; the launch name must parse.
    // SAFETY: balanced below; the shell items are dropped before.
    let inited = unsafe {
        windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        )
    }
    .is_ok();
    for p in &places {
        assert!(
            parse(&p.open).is_some(),
            "{} does not parse: {}",
            p.id,
            p.open
        );
    }
    if inited {
        // SAFETY: balances the `CoInitializeEx` above.
        unsafe { windows::Win32::System::Com::CoUninitialize() };
    }
}
