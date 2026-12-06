use super::*;
use std::time::Duration;

#[test]
fn level_from_env_value() {
    assert_eq!(parse_level(None), LevelFilter::Info);
    assert_eq!(parse_level(Some("debug")), LevelFilter::Debug);
    assert_eq!(parse_level(Some(" WARN ")), LevelFilter::Warn);
    assert_eq!(parse_level(Some("nonsense")), LevelFilter::Info);
}

#[test]
fn only_the_guard_rotates_and_only_when_full() {
    assert!(should_rotate(MAX_BYTES, true));
    assert!(!should_rotate(MAX_BYTES - 1, true));
    assert!(
        !should_rotate(MAX_BYTES * 2, false),
        "a short-lived process only appends"
    );
}

#[test]
fn timestamp_known_instants() {
    assert_eq!(timestamp(UNIX_EPOCH), "1970-01-01 00:00:00.000");
    // 2000-03-01 00:00:00 UTC (just after a leap day), 2026-12-04 13:45:56.789 UTC.
    assert_eq!(
        timestamp(UNIX_EPOCH + Duration::from_secs(951_868_800)),
        "2000-03-01 00:00:00.000"
    );
    assert_eq!(
        timestamp(UNIX_EPOCH + Duration::from_millis(1_796_391_956_789)),
        "2026-12-04 13:45:56.789"
    );
}

#[test]
fn rotation_moves_log_to_old() {
    let dir = std::env::temp_dir().join(format!("dbb-logger-test-{}", std::process::id()));
    let path = dir.join("dbb.log");
    let mut sink = open(&path).unwrap();
    sink.out.write_all(b"first\n").unwrap();
    rotate(&mut sink).unwrap();
    sink.out.write_all(b"second\n").unwrap();
    sink.out.flush().unwrap();
    assert_eq!(
        fs::read_to_string(dir.join("dbb.log.old")).unwrap(),
        "first\n"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "second\n");
    // A second rotation replaces the older .old file.
    rotate(&mut sink).unwrap();
    assert_eq!(
        fs::read_to_string(dir.join("dbb.log.old")).unwrap(),
        "second\n"
    );
    drop(sink);
    let _ = fs::remove_dir_all(&dir);
}
