//! The watch runs on a scratch key of its own under `HKEY_CURRENT_USER`; the bin's real key is never written.

use std::sync::mpsc;
use std::time::Duration;

use windows::{
    core::HSTRING,
    Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_SET_VALUE, REG_DWORD, REG_OPTION_VOLATILE,
    },
};

use super::*;

/// A scratch key that is deleted when the test ends.
struct Scratch {
    path: String,
    key: HKEY,
}

impl Scratch {
    fn create(name: &str) -> Self {
        let path = format!(r"Software\dbb-test-{name}-{}", std::process::id());
        let mut key = HKEY::default();
        // SAFETY: `key` is written on success and closed in `Drop`.
        unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                &HSTRING::from(path.as_str()),
                None,
                None,
                REG_OPTION_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut key,
                None,
            )
        }
        .ok()
        .expect("scratch key");
        Self { path, key }
    }

    fn write(&self, value: u32) {
        // SAFETY: the key is open for writing; the data is a local array.
        unsafe {
            RegSetValueExW(
                self.key,
                &HSTRING::from("v"),
                None,
                REG_DWORD,
                Some(&value.to_le_bytes()),
            )
        }
        .ok()
        .expect("write");
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // SAFETY: the key was created by `create`; closed and deleted once.
        unsafe {
            let _ = RegCloseKey(self.key);
            let _ = RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(self.path.as_str()));
        }
    }
}

const WAIT: Duration = Duration::from_secs(5);

#[test]
fn a_missing_key_gives_no_watch() {
    assert!(IconKeyWatch::start_at(r"Software\dbb-test-no-such-key", || {}).is_none());
}

#[test]
fn a_change_of_the_key_calls_notify_and_the_watch_stays_armed() {
    let scratch = Scratch::create("icon-key");
    let (tx, rx) = mpsc::channel();
    let watch = IconKeyWatch::start_at(&scratch.path, move || {
        let _ = tx.send(());
    })
    .expect("watch");
    for value in 1..=3 {
        scratch.write(value);
        assert!(rx.recv_timeout(WAIT).is_ok(), "change {value} was missed");
        // Writes made while the callback re-arms may be folded together; drain what is queued before the next one.
        while rx.try_recv().is_ok() {}
    }
    drop(watch);
}

#[test]
fn a_dropped_watch_calls_nothing_more() {
    let scratch = Scratch::create("icon-key-drop");
    let (tx, rx) = mpsc::channel();
    let watch = IconKeyWatch::start_at(&scratch.path, move || {
        let _ = tx.send(());
    })
    .expect("watch");
    drop(watch);
    scratch.write(1);
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
}

#[test]
fn the_bins_icon_key_is_the_documented_one() {
    assert!(ICON_KEY.contains("{645FF040-5081-101B-9F08-00AA002F954E}"));
    assert!(ICON_KEY.ends_with(r"\DefaultIcon"));
}
