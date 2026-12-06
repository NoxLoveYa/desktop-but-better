use super::*;

#[test]
fn info_and_above_are_flushed_debug_and_trace_are_not() {
    assert!(flushes(log::Level::Error) && flushes(log::Level::Warn) && flushes(log::Level::Info));
    assert!(!flushes(log::Level::Debug) && !flushes(log::Level::Trace));
}

#[test]
fn a_file_rotates_when_the_next_line_would_pass_the_limit() {
    assert!(!rotates(0, 10));
    assert!(!rotates(MAX_BYTES - 10, 10), "a line that fits exactly");
    assert!(rotates(MAX_BYTES - 10, 11));
    assert!(rotates(MAX_BYTES, 1));
    assert!(
        !rotates(0, MAX_BYTES as usize + 1),
        "an empty file takes any line"
    );
}

#[test]
fn a_running_log_moves_aside_at_the_limit_and_starts_again() {
    let dir = std::env::temp_dir().join(format!("dbb-logger-test-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("dbb-shell.log");
    let mut sink = Sink {
        out: BufWriter::new(
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .unwrap(),
        ),
        path: path.clone(),
        bytes: 0,
    };
    let line = "x".repeat(99_999) + "\n";
    for _ in 0..10 {
        sink.write(&line, false);
    }
    assert!(
        !path.with_extension("log.old").exists(),
        "1 MB is not reached yet"
    );
    for _ in 0..2 {
        sink.write(&line, true);
    }
    let old = fs::metadata(path.with_extension("log.old")).unwrap().len();
    let new = fs::metadata(&path).unwrap().len();
    assert_eq!(
        old,
        10 * 100_000,
        "the ten lines before the one that passed the limit"
    );
    assert_eq!(new, 2 * 100_000);
    assert_eq!(sink.bytes, new);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_log_that_cannot_move_aside_is_emptied_and_keeps_its_limit() {
    let dir = std::env::temp_dir().join(format!("dbb-logger-stuck-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("dbb-shell.log");
    // A directory where the `.old` file goes: the rename cannot succeed.
    fs::create_dir_all(path.with_extension("log.old")).unwrap();
    let mut sink = Sink {
        out: BufWriter::new(
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .unwrap(),
        ),
        path: path.clone(),
        bytes: 0,
    };
    let line = "x".repeat(99_999) + "\n";
    for _ in 0..25 {
        sink.write(&line, true);
    }
    let len = fs::metadata(&path).unwrap().len();
    assert!(
        len <= MAX_BYTES,
        "the file stays under the limit, holds {len}"
    );
    assert_eq!(sink.bytes, len, "the count follows the file");
    let text = fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("it was emptied"),
        "one line says what happened"
    );
    assert!(text.ends_with(&line), "the newest line is the last");
    let _ = fs::remove_dir_all(&dir);
}
