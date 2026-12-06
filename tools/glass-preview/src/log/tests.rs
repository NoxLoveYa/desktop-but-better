use super::*;

#[test]
fn append_creates_the_folder_and_adds_lines() {
    let dir = std::env::temp_dir().join(format!("glass-preview-log-{}", std::process::id()));
    let file = dir.join("nested").join("x.log");
    append(&file, "one");
    append(&file, "two");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\ntwo\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn logging_to_a_broken_path_does_not_panic() {
    // A file where a folder should be: create_dir_all fails, the write fails, nothing panics.
    let dir = std::env::temp_dir().join(format!("glass-preview-log-bad-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let blocker = dir.join("file");
    std::fs::write(&blocker, "x").unwrap();
    append(&blocker.join("sub").join("y.log"), "lost");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn line_helpers_do_not_panic() {
    stdout_line(format_args!("stdout {}", 1));
    stderr_line(format_args!("stderr {}", 2));
}
