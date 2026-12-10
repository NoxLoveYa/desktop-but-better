use super::*;

fn raw(friendly: Option<&str>, device: &str, internal: bool) -> Raw {
    Raw {
        friendly: friendly.map(str::to_string),
        device: device.to_string(),
        internal,
    }
}

#[test]
fn edid_names_are_shown() {
    let list = [
        raw(Some("DELL U2723QE"), r"\\.\DISPLAY1", false),
        raw(Some("LG ULTRAGEAR"), r"\\.\DISPLAY2", false),
    ];
    assert_eq!(names(&list), ["DELL U2723QE", "LG ULTRAGEAR"]);
}

#[test]
fn internal_without_edid_is_built_in() {
    assert_eq!(
        names(&[raw(None, r"\\.\DISPLAY1", true)]),
        ["Built-in display"]
    );
    // An internal panel with an EDID name keeps it.
    assert_eq!(
        names(&[raw(Some("LQ156M1"), r"\\.\DISPLAY1", true)]),
        ["LQ156M1"]
    );
}

#[test]
fn others_are_display_n_from_the_gdi_name() {
    let list = [
        raw(None, r"\\.\DISPLAY3", false),
        raw(Some("  "), r"\\.\DISPLAY12", false),
    ];
    assert_eq!(names(&list), ["Display 3", "Display 12"]);
}

#[test]
fn a_gdi_name_without_digits_uses_the_position() {
    assert_eq!(names(&[raw(None, "", false)]), ["Display 1"]);
    assert_eq!(
        names(&[raw(Some("A"), "", false), raw(None, "weird", false)]),
        ["A", "Display 2"]
    );
}

#[test]
fn equal_names_get_the_display_number() {
    let list = [
        raw(Some("DELL U2723QE"), r"\\.\DISPLAY1", false),
        raw(Some("DELL U2723QE"), r"\\.\DISPLAY2", false),
        raw(Some("LG"), r"\\.\DISPLAY3", false),
    ];
    assert_eq!(
        names(&list),
        ["DELL U2723QE (Display 1)", "DELL U2723QE (Display 2)", "LG"]
    );
}

#[test]
fn two_built_in_panels_are_told_apart() {
    let list = [
        raw(None, r"\\.\DISPLAY1", true),
        raw(None, r"\\.\DISPLAY4", true),
    ];
    assert_eq!(
        names(&list),
        [
            "Built-in display (Display 1)",
            "Built-in display (Display 4)"
        ]
    );
}

#[test]
fn no_displays_no_names() {
    assert!(names(&[]).is_empty());
}

#[test]
fn gdi_number_reads_the_trailing_digits() {
    assert_eq!(gdi_number(r"\\.\DISPLAY1"), Some(1));
    assert_eq!(gdi_number(r"\\.\DISPLAY10"), Some(10));
    assert_eq!(gdi_number(r"\\.\DISPLAY"), None);
    assert_eq!(gdi_number(""), None);
}

/// Machine test: reads the real displays (no change). `cargo test -p dbb-win display::snapshot -- --ignored --nocapture`.
#[test]
#[ignore = "reads the real displays"]
fn machine_snapshot_lists_the_monitors() {
    // The first call warms the system's caches; the budget of `docs/display-item.md` 7.1 is for a popover open, which is
    // mostly warm, so both are printed.
    let t0 = std::time::Instant::now();
    let first = snapshot();
    let cold = t0.elapsed();
    let t1 = std::time::Instant::now();
    let snap = snapshot();
    let warm = t1.elapsed();
    println!("snapshot: first {cold:?}, second {warm:?} (budget 5 ms)");
    println!("topology: {:?}, remote: {}", snap.topology, snap.remote);
    for d in &snap.displays {
        println!(
            "  {:?} device {} monitor {:#x} primary {} internal {} hdr {:?} target {:?}\n    path {}",
            d.name, d.device, d.monitor, d.primary, d.internal, d.hdr, d.target, d.path
        );
    }
    assert_eq!(first, snap);
    assert!(!snap.remote);
    assert!(!snap.displays.is_empty());
    assert!(snap.displays.iter().all(|d| !d.name.is_empty()));
}
