//! Explorer's primary taskbar window and process, looked up once and checked cheaply on every call.
//!
//! The lookup enumerates every top-level window (`dbb_taskbar::os::windows::explorer_primary_taskbar`, then the image of the
//! owner). Every app bar call used to do it twice or more (the hung check, the target of the send), so a layout of a few bars
//! and each notification from a bar's window procedure paid dozens of enumerations on the UI thread. Now the lookup runs when
//! there is nothing cached, when the cached window is gone or belongs to another process (explorer restarted), and on
//! `TaskbarCreated` ([`refresh`]).

use std::sync::{Mutex, MutexGuard};

use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsWindow},
};

use super::ExplorerId;

/// The identity last found, and the rule for when it still holds.
#[derive(Debug, Default)]
pub(super) struct IdCache(Option<ExplorerId>);

impl IdCache {
    pub(super) const fn new() -> Self {
        Self(None)
    }

    /// The cached identity while `valid` says it still stands; otherwise `find` runs and its answer is kept (`None` clears).
    pub(super) fn get(
        &mut self,
        valid: impl FnOnce(ExplorerId) -> bool,
        find: impl FnOnce() -> Option<ExplorerId>,
    ) -> Option<ExplorerId> {
        if let Some(id) = self.0.filter(|id| valid(*id)) {
            return Some(id);
        }
        self.refresh(find)
    }

    /// `find` runs whatever is cached (`TaskbarCreated`).
    pub(super) fn refresh(
        &mut self,
        find: impl FnOnce() -> Option<ExplorerId>,
    ) -> Option<ExplorerId> {
        self.0 = find();
        self.0
    }
}

static CACHE: Mutex<IdCache> = Mutex::new(IdCache::new());

fn lock() -> MutexGuard<'static, IdCache> {
    CACHE.lock().unwrap_or_else(|p| p.into_inner())
}

/// Explorer's own window and process, enumerating the windows now.
fn find() -> Option<ExplorerId> {
    crate::tray::host::find_explorer_tray(0).map(|(hwnd, pid)| ExplorerId { hwnd, pid })
}

/// The cached window still exists and still belongs to the process it was found with (a window handle is not reused by
/// another process while it lives, and explorer's new window is a new handle).
fn still_there(id: ExplorerId) -> bool {
    let hwnd = HWND(id.hwnd as *mut std::ffi::c_void);
    let mut pid = 0u32;
    // SAFETY: both calls accept any handle value; `pid` is a live local.
    unsafe {
        IsWindow(Some(hwnd)).as_bool() && {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            pid == id.pid
        }
    }
}

/// Explorer's identity for a call: the cached one when it still stands, else a new lookup.
pub fn cached() -> Option<ExplorerId> {
    lock().get(still_there, find)
}

/// Explorer's identity from a new lookup (`TaskbarCreated`, the relayout ladder); the cache keeps it.
pub fn refresh() -> Option<ExplorerId> {
    lock().refresh(find)
}
