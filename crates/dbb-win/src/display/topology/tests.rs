use super::*;

fn path(source: u32, internal: bool) -> PathFact {
    PathFact {
        source: (1, 0, source),
        internal,
    }
}

#[test]
fn no_path_no_mode() {
    assert_eq!(topology_of(&[], None), None);
    assert_eq!(topology_of(&[], Some(Topology::Extend)), None);
}

#[test]
fn paths_on_one_source_are_a_clone() {
    assert_eq!(
        topology_of(&[path(0, true), path(0, false)], None),
        Some(Topology::Clone)
    );
    // Three displays, two of them on one source: a clone group in the mix reads as Duplicate.
    assert_eq!(
        topology_of(&[path(0, false), path(1, false), path(0, false)], None),
        Some(Topology::Clone)
    );
}

#[test]
fn the_same_source_id_on_two_adapters_is_not_a_clone() {
    let a = PathFact {
        source: (1, 0, 0),
        internal: true,
    };
    let b = PathFact {
        source: (2, 0, 0),
        internal: false,
    };
    assert_eq!(topology_of(&[a, b], None), Some(Topology::Extend));
}

#[test]
fn several_sources_are_extend() {
    assert_eq!(
        topology_of(&[path(0, true), path(1, false)], None),
        Some(Topology::Extend)
    );
    assert_eq!(
        topology_of(&[path(0, false), path(1, false), path(2, false)], None),
        Some(Topology::Extend)
    );
}

#[test]
fn one_internal_path_is_pc_screen_only() {
    assert_eq!(
        topology_of(&[path(0, true)], None),
        Some(Topology::Internal)
    );
    // The database does not overrule a laptop panel.
    assert_eq!(
        topology_of(&[path(0, true)], Some(Topology::External)),
        Some(Topology::Internal)
    );
}

#[test]
fn one_external_path_is_second_screen_only() {
    assert_eq!(
        topology_of(&[path(0, false)], None),
        Some(Topology::External)
    );
    assert_eq!(
        topology_of(&[path(0, false)], Some(Topology::External)),
        Some(Topology::External)
    );
    // A stale database entry that says Extend or Duplicate does not make an external screen "PC screen".
    assert_eq!(
        topology_of(&[path(0, false)], Some(Topology::Extend)),
        Some(Topology::External)
    );
}

#[test]
fn a_desktop_tie_goes_to_the_database() {
    assert_eq!(
        topology_of(&[path(0, false)], Some(Topology::Internal)),
        Some(Topology::Internal)
    );
}

#[test]
fn flags_and_modes_round_trip() {
    for mode in MODES {
        assert_eq!(from_flag(flag(mode)), Some(mode));
    }
    assert_eq!(flag(Topology::Internal).0, 1);
    assert_eq!(flag(Topology::Clone).0, 2);
    assert_eq!(flag(Topology::Extend).0, 4);
    assert_eq!(flag(Topology::External).0, 8);
    assert_eq!(from_flag(SET_DISPLAY_CONFIG_FLAGS(0)), None);
    assert_eq!(from_flag(SET_DISPLAY_CONFIG_FLAGS(3)), None);
    assert_eq!(from_flag(SDC_APPLY), None);
}

#[test]
fn database_ids_map_to_modes() {
    assert_eq!(from_database_id(1), Some(Topology::Internal));
    assert_eq!(from_database_id(2), Some(Topology::Clone));
    assert_eq!(from_database_id(4), Some(Topology::Extend));
    assert_eq!(from_database_id(8), Some(Topology::External));
    assert_eq!(from_database_id(0), None);
    assert_eq!(from_database_id(3), None);
}

#[test]
fn internal_output_technologies() {
    assert!(is_internal(i32::MIN)); // DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
    assert!(is_internal(11)); // DisplayPort embedded
    assert!(is_internal(13)); // UDI embedded
    assert!(is_internal(6)); // LVDS
    assert!(!is_internal(5)); // HDMI
    assert!(!is_internal(10)); // DisplayPort external
    assert!(!is_internal(-1)); // other
}

#[test]
fn modes_count_and_access() {
    let mut modes = Modes::default();
    assert_eq!(modes.count(), 0);
    modes.set(Topology::Extend, true);
    modes.set(Topology::Clone, true);
    assert!(modes.get(Topology::Extend) && modes.get(Topology::Clone));
    assert!(!modes.get(Topology::Internal) && !modes.get(Topology::External));
    assert_eq!(modes.count(), 2);
}

#[test]
fn win32_error_prints_its_code() {
    assert_eq!(Win32Error(1610).to_string(), "error 1610");
}

/// Machine test: asks the system which modes validate and reads the current one. `SDC_VALIDATE` and reads only, nothing is
/// applied. `cargo test -p dbb-win display::topology -- --ignored --nocapture`.
#[test]
#[ignore = "asks the real displays"]
fn machine_validate_and_current_mode() {
    let t0 = std::time::Instant::now();
    let modes = validate_all();
    let validate_time = t0.elapsed();
    let (paths, _) = query_active().expect("active paths");
    let t1 = std::time::Instant::now();
    let now = current(&paths);
    let current_time = t1.elapsed();
    println!("validate (4 modes): {modes:?} in {validate_time:?}");
    println!(
        "current mode: {now:?} from {} paths in {current_time:?}",
        paths.len()
    );
    assert!(modes.count() >= 1);
    assert!(now.is_some());
}
