//! Acceptance check A1: no window of ours has a display affinity, ever.
//!
//! Every window the harness or a source creates is registered here. `check` logs
//! `GetWindowDisplayAffinity` of each one and fails on anything but `WDA_NONE`; the registry
//! remembers a failure so the exit code can report it.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, MutexGuard,
};

use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_MONITOR, WDA_NONE,
    WINDOW_DISPLAY_AFFINITY,
};

use super::win::hwnd_from_value;

#[derive(Clone, Default)]
pub struct Registry {
    windows: Arc<Mutex<Vec<(String, isize)>>>,
    failed: Arc<AtomicBool>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// `WDA_NONE (0x0)` style text for an affinity value.
pub fn describe(affinity: u32) -> String {
    let name = match WINDOW_DISPLAY_AFFINITY(affinity) {
        WDA_NONE => "WDA_NONE",
        WDA_MONITOR => "WDA_MONITOR",
        WDA_EXCLUDEFROMCAPTURE => "WDA_EXCLUDEFROMCAPTURE",
        _ => "other",
    };
    format!("{name} (0x{affinity:X})")
}

impl Registry {
    pub fn register(&self, name: &str, hwnd: isize) {
        lock(&self.windows).push((name.to_string(), hwnd));
    }

    /// The window registered under `name` (the first one), if any.
    pub fn find(&self, name: &str) -> Option<isize> {
        lock(&self.windows)
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, h)| *h)
    }

    /// Forget a window that was destroyed.
    pub fn unregister(&self, hwnd: isize) {
        lock(&self.windows).retain(|(_, h)| *h != hwnd);
    }

    /// True when any `check` so far found an affinity.
    pub fn ever_failed(&self) -> bool {
        self.failed.load(Ordering::SeqCst)
    }

    /// Logs every registered window and returns true when all are `WDA_NONE`. `phase` is
    /// "start", "running" or "exit".
    pub fn check(&self, phase: &str) -> bool {
        let windows = lock(&self.windows).clone();
        let mut ok = true;
        for (name, hwnd) in &windows {
            let mut affinity = 0u32;
            let line = match unsafe {
                GetWindowDisplayAffinity(hwnd_from_value(*hwnd), &mut affinity)
            } {
                Ok(()) => {
                    ok &= affinity == WDA_NONE.0;
                    describe(affinity)
                }
                Err(e) => {
                    ok = false;
                    format!("error: {e}")
                }
            };
            println!("A1 affinity [{phase}] {name} (hwnd 0x{hwnd:X}): {line}");
        }
        if windows.is_empty() {
            println!("A1 affinity [{phase}]: no windows registered");
            ok = false;
        }
        if !ok {
            self.failed.store(true, Ordering::SeqCst);
        }
        ok
    }
}
