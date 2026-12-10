use std::path::PathBuf;

use windows::Win32::{
    Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::WaitForSingleObject,
};

use super::*;

/// A temp folder the test owns, removed at the end.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("dbb-dir-watch-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn wait(handle: HANDLE, ms: u32) -> bool {
    // SAFETY: the handle is an open change notification owned by the test's `DirWatch`.
    let r = unsafe { WaitForSingleObject(handle, ms) };
    assert!(
        r == WAIT_OBJECT_0 || r == WAIT_TIMEOUT,
        "wait returned {r:?}"
    );
    r == WAIT_OBJECT_0
}

#[test]
fn quiet_folder_does_not_signal() {
    let tmp = TempDir::new("quiet");
    let watch = DirWatch::open(&tmp.0).unwrap();
    assert!(!wait(watch.handle(), 100));
}

#[test]
fn a_file_write_signals_and_rearm_waits_for_the_next() {
    let tmp = TempDir::new("write");
    let watch = DirWatch::open(&tmp.0).unwrap();
    std::fs::write(tmp.0.join("a.txt"), b"a").unwrap();
    assert!(wait(watch.handle(), 5000), "no signal after a write");
    // One write can signal more than once: take signals until the folder is quiet, then rearm.
    watch.rearm().unwrap();
    while wait(watch.handle(), 200) {
        watch.rearm().unwrap();
    }
    std::fs::write(tmp.0.join("b.txt"), b"b").unwrap();
    assert!(
        wait(watch.handle(), 5000),
        "no signal after rearm and a second write"
    );
}

#[test]
fn a_new_folder_signals() {
    let tmp = TempDir::new("mkdir");
    let watch = DirWatch::open(&tmp.0).unwrap();
    std::fs::create_dir(tmp.0.join("sub")).unwrap();
    assert!(wait(watch.handle(), 5000));
}

#[test]
fn a_missing_folder_is_an_error() {
    let tmp = TempDir::new("missing");
    let err = DirWatch::open(&tmp.0.join("nope"))
        .err()
        .expect("opened a missing folder");
    assert!(err.contains("FindFirstChangeNotificationW"), "{err}");
}
