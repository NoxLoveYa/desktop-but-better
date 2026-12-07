use super::*;

#[test]
fn a_higher_level_is_elevated_the_same_or_lower_is_not() {
    assert!(classify(MEDIUM, Read::Level(0x3000)), "high");
    assert!(classify(MEDIUM, Read::Level(0x4000)), "system");
    assert!(!classify(MEDIUM, Read::Level(MEDIUM)));
    assert!(!classify(MEDIUM, Read::Level(0x1000)), "low");
    assert!(!classify(MEDIUM, Read::Level(0)), "untrusted");
}

#[test]
fn it_compares_with_our_own_level_not_with_medium() {
    // dbb-shell itself elevated: Task Manager is then no higher than us.
    assert!(!classify(0x3000, Read::Level(0x3000)));
    assert!(classify(0x3000, Read::Level(0x4000)));
}

#[test]
fn a_refusal_counts_as_above_and_a_gone_process_does_not() {
    assert!(classify(MEDIUM, Read::Denied));
    assert!(!classify(MEDIUM, Read::Gone));
}

#[test]
fn the_cache_reads_once_per_process() {
    let mut c = Cache::default();
    let mut reads = 0;
    for _ in 0..5 {
        assert!(c.get_or_read(10, 111, || {
            reads += 1;
            true
        }));
    }
    assert_eq!(reads, 1);
    assert!(!c.get_or_read(11, 5, || {
        reads += 1;
        false
    }));
    assert_eq!(reads, 2, "another process reads again");
    assert!(c.get_or_read(10, 111, || unreachable!("cached")));
}

#[test]
fn a_reused_process_id_with_another_start_time_reads_again() {
    let mut c = Cache::default();
    assert!(c.get_or_read(10, 111, || true));
    // The process ended and its id went to a new one, which is not elevated.
    assert!(!c.get_or_read(10, 222, || false));
    assert!(!c.get_or_read(10, 222, || unreachable!("cached")));
}

#[test]
fn the_cache_starts_over_when_it_is_full() {
    let mut c = Cache::default();
    for pid in 0..CACHE_CAP as u32 {
        c.get_or_read(pid + 1, 1, || false);
    }
    assert_eq!(c.answers.len(), CACHE_CAP);
    c.get_or_read(9999, 1, || true);
    assert_eq!(c.answers.len(), 1);
}

#[test]
fn our_own_process_is_not_above_us_and_a_zero_pid_is_not_elevated() {
    assert!(!is_elevated(std::process::id()));
    assert!(!is_elevated(0));
}

#[test]
fn our_own_level_is_read() {
    assert!(own_level() >= 0x1000, "{:#x}", own_level());
}
